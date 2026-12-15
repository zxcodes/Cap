use super::*;
use crate::editor_window::{self, ArrivingFrame, EditorFrame};
use gpui::{AppContext, AsyncApp, Bounds, WindowBounds, WindowHandle, WindowOptions, size};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

type WindowId = WindowHandle<EditorWindow>;
type Event = (&'static str, Arc<()>, Instant);
static EVENTS: LazyLock<(flume::Sender<Event>, flume::Receiver<Event>)> =
    LazyLock::new(flume::unbounded);
static RENDERS: AtomicUsize = AtomicUsize::new(0);
static ESTIMATES: AtomicUsize = AtomicUsize::new(0);
static AWAIT_PARTIAL: AtomicBool = AtomicBool::new(false);

pub(super) fn estimate_start() {
    ESTIMATES.fetch_add(1, Ordering::Relaxed);
}

pub(super) fn partial(request: &Arc<()>) {
    if AWAIT_PARTIAL.swap(false, Ordering::Relaxed) {
        mark("partial", request);
    }
}

pub(super) fn mark(stage: &'static str, request: &Arc<()>) {
    if stage == "dispatch" {
        RENDERS.fetch_add(1, Ordering::Relaxed);
    }
    EVENTS
        .0
        .send((stage, request.clone(), Instant::now()))
        .unwrap();
}

fn update<T>(
    h: WindowId,
    cx: &mut AsyncApp,
    f: impl FnOnce(&mut EditorWindow, &mut Window, &mut Context<EditorWindow>) -> T,
) -> T {
    h.update(cx, f).unwrap()
}

fn draw(h: WindowId, cx: &mut AsyncApp, label: &str) {
    cx.update(|cx| {
        crate::draw_bench::timed_draw(h.into(), cx).unwrap();
        if let Some(dir) = std::env::var_os("PREVIEW_SCENES")
            && matches!(
                label,
                "open-loading"
                    | "open"
                    | "clipboard-switch"
                    | "web-settled"
                    | "error"
                    | "fallback_recovery"
            )
        {
            gpui::AnyWindowHandle::from(h)
                .update(cx, |_, window, _| {
                    window
                        .render_to_image()
                        .unwrap()
                        .save(PathBuf::from(dir).join(format!("{label}.png")))
                        .unwrap();
                })
                .unwrap();
        }
    });
}

async fn event(what: &str, request: &Arc<()>, start: Instant) -> f64 {
    let (stage, actual, when) = EVENTS.1.recv_async().await.unwrap();
    assert_eq!(stage, what);
    assert!(Arc::ptr_eq(request, &actual), "stale request at {stage}");
    when.saturating_duration_since(start).as_secs_f64() * 1000.
}

fn request(
    h: WindowId,
    cx: &mut AsyncApp,
    action: impl FnOnce(&mut EditorWindow, &mut Window, &mut Context<EditorWindow>),
) -> (Arc<()>, Instant) {
    update(h, cx, |editor, window, cx| {
        let t = Instant::now();
        action(editor, window, cx);
        let ui = editor.export.as_ref().unwrap();
        assert!(ui.estimate_loading && ui.preview_stats.is_none());
        (ui.preview_request.clone(), t)
    })
}

async fn measure(
    h: WindowId,
    cx: &mut AsyncApp,
    name: &str,
    job: (Arc<()>, Instant),
    settle: bool,
) -> (String, f64) {
    let (id, start) = job;
    draw(h, cx, &format!("{name}-loading"));
    let dispatch = event("dispatch", &id, start).await;
    let image_ms = event("image", &id, start).await;
    draw(h, cx, name);
    let drawn = start.elapsed().as_secs_f64() * 1000.;
    let (image, width, height, frames, mb, fps) = update(h, cx, |editor, _, _| {
        let ui = editor.export.as_ref().unwrap();
        assert!(ui.preview_error.is_none(), "{:?}", ui.preview_error);
        let stats = ui.preview_stats.as_ref().unwrap();
        let image = ui.preview.clone().unwrap();
        (
            image,
            stats.width,
            stats.height,
            stats.total_frames,
            stats.estimated_size_mb,
            ui.fps,
        )
    });
    let mut estimate_ms = None;
    let mut size = None;
    if settle {
        estimate_ms = Some(event("settled", &id, start).await);
        size = update(h, cx, |editor, _, _| {
            let ui = editor.export.as_ref().unwrap();
            assert!(!ui.estimate_loading);
            assert!(ui.preview_task.as_ref().unwrap().is_ready());
            assert!(
                !editor
                    .instance
                    .as_ref()
                    .unwrap()
                    .export_preview_active
                    .load(Ordering::Acquire)
            );
            ui.estimate.as_ref().map(|v| v.size_range_mb)
        });
        draw(h, cx, &format!("{name}-settled"));
    }
    let pixels = image.as_bytes(0).unwrap();
    assert_eq!(pixels.len(), (width * height * 4) as usize);
    let hash = format!("{:x}", Sha256::digest(pixels));
    println!(
        "{}",
        serde_json::json!({"case":name,"dispatch_ms":dispatch,"image_ms":image_ms,"draw_ms":drawn,"settled_ms":estimate_ms,"estimate_mb":size,"width":width,"height":height,"frames":frames,"fps":fps,"predicted_mb":mb,"sha256":hash})
    );
    (hash, mb)
}

fn compression(
    quality: ExportCompression,
) -> impl FnOnce(&mut EditorWindow, &mut Window, &mut Context<EditorWindow>) {
    move |editor, window, cx| {
        let ui = editor.export.as_mut().unwrap();
        ui.compression = quality;
        ui.custom_bpp = None;
        ui.persist();
        editor.refresh_export_preview(window, cx);
        cx.notify();
    }
}

async fn destinations(h: WindowId, cx: &mut AsyncApp) {
    AWAIT_PARTIAL.store(true, Ordering::Relaxed);
    let (id, opened) = request(h, cx, EditorWindow::open_export);
    draw(h, cx, "opening");
    let _ = event("dispatch", &id, opened).await;
    let _ = event("image", &id, opened).await;
    draw(h, cx, "image");
    let partial_ms = event("partial", &id, opened).await;
    draw(h, cx, "partial");
    println!(
        "{}",
        serde_json::json!({"case":"partial","first_estimate_ms":partial_ms})
    );
    let (initial, bpp) = update(h, cx, |e, _, _| {
        let ui = e.export.as_ref().unwrap();
        assert!(ui.estimate_loading && ui.estimate.is_some());
        assert_eq!(ui.destination, ExportDestination::File);
        (ui.preview.clone().unwrap(), ui.bpp())
    });
    let initial_hash = Sha256::digest(initial.as_bytes(0).unwrap());
    for (name, dest) in [
        ("clipboard", ExportDestination::Clipboard),
        ("file", ExportDestination::File),
        ("again", ExportDestination::File),
        ("link", ExportDestination::Link),
        ("local", ExportDestination::File),
    ] {
        let nr = RENDERS.load(Ordering::Relaxed);
        let ne = ESTIMATES.load(Ordering::Relaxed);
        let (start, id, replaced, retained, loading, available) = update(h, cx, |e, w, c| {
            let ui = e.export.as_ref().unwrap();
            let prev = ui.preview_request.clone();
            let cancels = ui.estimate_cancel.clone();
            let start = Instant::now();
            e.select_export_destination(dest, w, c);
            let ui = e.export.as_ref().unwrap();
            assert_eq!(ui.destination, dest);
            let replaced = !Arc::ptr_eq(&prev, &ui.preview_request);
            assert_eq!(cancels.load(Ordering::Acquire), replaced);
            (
                start,
                ui.preview_request.clone(),
                replaced,
                ui.preview_stats.is_some(),
                ui.estimate_loading,
                ui.estimate.is_some(),
            )
        });
        draw(h, cx, &format!("{name}-switch"));
        if replaced {
            event("dispatch", &id, start).await;
            event("image", &id, start).await;
            draw(h, cx, &format!("{name}-refreshed"));
        }
        let draw_ms = start.elapsed().as_secs_f64() * 1000.;
        let settled = if loading {
            event("settled", &id, start).await
        } else {
            draw_ms
        };
        draw(h, cx, &format!("{name}-final"));
        let (image, predicted, size) = update(h, cx, |e, _, _| {
            let ui = e.export.as_ref().unwrap();
            assert!(!ui.estimate_loading && ui.preview_error.is_none());
            assert_eq!(ui.bpp() == bpp, dest != ExportDestination::Link);
            assert_eq!(store::load().export.unwrap().export_to, dest.slug());
            (
                ui.preview.clone().unwrap(),
                ui.preview_stats.as_ref().unwrap().estimated_size_mb,
                ui.estimate.as_ref().unwrap().size_range_mb,
            )
        });
        let hash = Sha256::digest(image.as_bytes(0).unwrap());
        assert_eq!(hash == initial_hash, dest != ExportDestination::Link);
        println!(
            "{}",
            serde_json::json!({"case":name, "renders":RENDERS.load(Ordering::Relaxed)-nr, "estimates":ESTIMATES.load(Ordering::Relaxed)-ne, "kept_stats":retained, "kept_estimate":available, "draw_ms":draw_ms,"settled_ms":settled,"predicted_mb":predicted,"estimate_mb":size,"sha256":format!("{hash:x}")})
        );
    }
}

async fn controls(h: WindowId, cx: &mut AsyncApp) {
    let job = request(h, cx, |e, w, c| {
        e.open_export(w, c);
        let ui = e.export.as_mut().unwrap();
        ui.set_destination(ExportDestination::Link);
        ui.format = ExportFormatKind::Mp4;
        ui.cursor_only = false;
        e.normalize_loaded_export_options();
        e.refresh_export_preview(w, c);
        c.notify();
    });
    let _ = measure(h, cx, "reupload", job, true).await;
    let job = request(h, cx, compression(ExportCompression::Maximum));
    let _ = event("dispatch", &job.0, job.1).await;
    for _ in 0..6 {
        let previous = update(h, cx, |e, _, _| {
            e.export.as_ref().unwrap().estimate_cancel.clone()
        });
        let _ = request(h, cx, compression(ExportCompression::Web));
        assert!(previous.load(Ordering::Acquire));
        cx.background_executor()
            .timer(Duration::from_millis(12))
            .await;
    }
    let job = request(h, cx, compression(ExportCompression::Potato));
    let _ = measure(h, cx, "burst", job, true).await;
    for format in [ExportFormatKind::Tracks, ExportFormatKind::Audio] {
        update(h, cx, |e, w, c| {
            e.choose_export_format(format, w, c);
            let ui = e.export.as_ref().unwrap();
            assert!(
                !ui.estimate_loading && ui.preview_task.is_none() && ui.preview_stats.is_none()
            );
        });
    }
    let job = request(h, cx, |e, w, c| {
        e.choose_export_format(ExportFormatKind::Mp4, w, c)
    });
    let _ = measure(h, cx, "video_again", job, true).await;
    let job = request(h, cx, |e, w, c| {
        e.export
            .as_mut()
            .unwrap()
            .choose_resolution(ExportResolution::P4k);
        e.refresh_export_preview(w, c);
    });
    let _ = measure(h, cx, "4k", job, false).await;
    update(h, cx, |e, w, c| {
        e.choose_export_format(ExportFormatKind::Tracks, w, c);
        e.export
            .as_mut()
            .unwrap()
            .choose_resolution(ExportResolution::P480);
    });
    let job = request(h, cx, |e, w, c| {
        e.choose_export_format(ExportFormatKind::Gif, w, c)
    });
    let _ = measure(h, cx, "gif", job, false).await;
    let job = request(h, cx, |e, w, c| {
        let ui = e.export.as_mut().unwrap();
        ui.format = ExportFormatKind::Mp4;
        ui.cursor_only = true;
        e.refresh_export_preview(w, c);
    });
    let _ = measure(h, cx, "cursor", job, false).await;
    let instance = update(h, cx, |e, w, c| {
        let cancelled = e.export.as_ref().unwrap().estimate_cancel.clone();
        e.close_export(w, c);
        assert!(cancelled.load(Ordering::Acquire));
        e.instance.take().unwrap()
    });
    let path = update(h, cx, |e, _, _| {
        std::mem::replace(&mut e.project_path, PathBuf::from("/no/such/fixture.cap"))
    });
    let job = request(h, cx, EditorWindow::open_export);
    for stage in ["dispatch", "image", "settled"] {
        event(stage, &job.0, job.1).await;
    }
    update(h, cx, |e, _, _| {
        assert!(e.export.as_ref().unwrap().preview_error.is_some());
        e.project_path = path;
    });
    draw(h, cx, "error");
    let job = request(h, cx, |e, w, c| {
        e.export.as_mut().unwrap().cursor_only = false;
        e.refresh_export_preview(w, c);
    });
    let _ = measure(h, cx, "fallback_recovery", job, false).await;
    event(
        "settled",
        &update(h, cx, |e, _, _| {
            e.export.as_ref().unwrap().preview_request.clone()
        }),
        Instant::now(),
    )
    .await;
    update(h, cx, |e, w, c| {
        e.set_instance(instance);
        e.refresh_export_preview(w, c);
        let old = e.export.as_ref().unwrap().estimate_cancel.clone();
        e.close_export(w, c);
        assert!(old.load(Ordering::Acquire));
    });
    let job = request(h, cx, EditorWindow::open_export);
    let _ = measure(h, cx, "recovered", job, true).await;
}

async fn drive(h: WindowId, cx: &mut AsyncApp) {
    draw(h, cx, "editor");
    if std::env::var_os("PREVIEW_DESTINATIONS").is_some() {
        destinations(h, cx).await;
    } else if std::env::var_os("PREVIEW_CONTROLS").is_some() {
        controls(h, cx).await;
    } else {
        let job = request(h, cx, EditorWindow::open_export);
        let first = measure(h, cx, "open", job, true).await;
        update(h, cx, EditorWindow::close_export);
        draw(h, cx, "editor-return");
        let job = request(h, cx, EditorWindow::open_export);
        let second = measure(h, cx, "reopen", job, true).await;
        assert_eq!(first, second);
        let job = request(h, cx, compression(ExportCompression::Web));
        let low = measure(h, cx, "web", job, true).await;
        assert_ne!(first.0, low.0);
        assert!(first.1 > low.1);
        let job = request(h, cx, compression(ExportCompression::Maximum));
        let high = measure(h, cx, "maximum", job, true).await;
        assert_eq!(first, high);
    }
    let editor = update(h, cx, |e, w, c| {
        e.close_export(w, c);
        e.take_instance().unwrap()
    });
    gpui_tokio::Tokio::spawn(cx, async move {
        editor.dispose().await;
    })
    .await
    .unwrap();
    assert!(EVENTS.1.is_empty());
    std::process::exit(0);
}

pub(crate) fn run() {
    let root = PathBuf::from(std::env::var_os("PREVIEW_PROBE").unwrap());
    assert!(store::app_data_override().is_some());
    tracing_subscriber::fmt()
        .with_env_filter("warn")
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    let runtime = crate::app_runtime();
    let runtime_handle = runtime.handle().clone();
    crate::i18n::init(Some("en"));
    crate::streaming_mode::init(false);
    let summary = editor_window::preflight(&root).unwrap();
    let (tx, rx) = flume::bounded(4);
    let instance = runtime.block_on(async {
        let instance = cap_editor::EditorInstance::new_with_startup_inputs(
            root.clone(),
            |_| {},
            editor_window::make_frame_callback(tx, Arc::default()),
            None,
            cap_editor::EditorFrameFormat::BgraSurface,
            Arc::new(cap_editor::AudioOutput::new_headless(Box::new(|_, _| {}))),
            cap_editor::EditorStartupInputs {
                recordings: Some(summary.recordings.clone()),
                completed_audio: None,
            },
        )
        .await
        .unwrap();
        for segment in instance.segment_medias.iter() {
            segment.audio.get().await.unwrap();
            segment.system_audio.get().await.unwrap();
        }
        instance
    });
    let config = instance.project_config.1.borrow().clone();
    gpui_platform::application()
        .with_assets(crate::assets::Assets)
        .run(move |cx| {
            gpui_tokio::init_from_handle(cx, runtime_handle);
            crate::assets::Assets.load_fonts(cx).unwrap();
            crate::theme::init(store::AppTheme::Light, cx);
            let _session = crate::session::RecordingSession::init(cx);
            crate::sign_in::SignIn::init(cx);
            let h = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                            None,
                            size(px(1240.), px(800.)),
                            cx,
                        ))),
                        focus: false,
                        show: false,
                        titlebar: None,
                        ..Default::default()
                    },
                    |window, cx| cx.new(|cx| EditorWindow::new(root, window, cx)),
                )
                .unwrap();
            h.update(cx, |editor, window, cx| {
                editor.set_summary(summary, window, cx);
                editor.set_project(config, window, cx);
                editor.set_instance(instance.clone());
                editor_window::request_frame(&instance, 0, editor.preview_resolution());
            })
            .unwrap();
            cx.spawn(async move |cx| {
                let (output, layout) = rx.recv_async().await.unwrap();
                let cap_editor::EditorFrameOutput::Surface(frame) = output else {
                    panic!("no native surface");
                };
                update(h, cx, |e, w, c| {
                    e.frame_arrived(
                        EditorFrame {
                            number: frame.frame_number,
                            frame: ArrivingFrame::Ready(editor_window::surface_preview_frame(
                                frame,
                            )),
                            layout,
                        },
                        w,
                        c,
                    )
                });
                drive(h, cx).await;
            })
            .detach();
        });
}
