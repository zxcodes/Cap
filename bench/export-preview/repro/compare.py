from pathlib import Path
import json
import statistics
import sys

root = Path(sys.argv[1])
before, after = [sorted(root.glob(f"[0-9][0-9]-{build}-*.jsonl")) for build in ("base", "after")]
assert len(before) == len(after) and len(before) >= 2
samples = {}
for left, right in zip(before, after):
    assert left.name.replace("-base-", "-after-") == right.name
    a, b = [[json.loads(s) for s in file.read_text().splitlines()] for file in (left, right)]
    assert len(a) == len(b) == (6 if 'destinations' in left.name else 4)
    for x, y in zip(a, b):
        name = x["case"]
        for key in ["case", "width", "height", "frames", "fps", "predicted_mb", "sha256"]:
            assert x.get(key) == y.get(key), (left, key, x, y)
        if name != "partial":
            for row in (x, y):
                lo, hi = row["estimate_mb"]
                assert 0 < lo <= hi, (left, row)
        if "renders" in x:
            local = name in {"clipboard", "file", "again"}
            assert x["renders"] == x["estimates"] == 1
            assert y["renders"] == y["estimates"] == int(not local)
            assert y["kept_stats"] == y["kept_estimate"] == local
            assert not x["kept_stats"] and not x["kept_estimate"]
        samples.setdefault(name, []).append((x,y))
    if 'destinations' not in left.name:
        for side in [a,b]:
            assert side[0]['estimate_mb'] == side[1]['estimate_mb'] == side[3]['estimate_mb']
            assert sum(side[2]['estimate_mb']) < sum(side[0]['estimate_mb'])
    else:
        for side in [a,b]:
            assert side[1]['estimate_mb'] == side[2]['estimate_mb'] == side[3]['estimate_mb'] == side[5]['estimate_mb']
            assert sum(side[4]['estimate_mb']) < sum(side[1]['estimate_mb'])
assert len(samples) == 10
print('case\tmetric\tpairs\tbefore median\tafter median\tsaved\tsaved %\tpairs faster')
for name, runs in samples.items():
    assert len(runs)*2 == len(before)
    for metric in ('dispatch_ms','image_ms','draw_ms','first_estimate_ms','settled_ms','renders','estimates'):
        if metric not in runs[0][0]:
            continue
        a,b = [statistics.median(row[i][metric] for row in runs) for i in [0,1]]
        better = sum(l[metric] > r[metric] for l,r in runs)
        print(f'{name}\t{metric}\t{len(runs)}\t{a:.3f}\t{b:.3f}\t{a-b:.3f}\t{(1-b/a)*100:.1f}%\t{better}')
