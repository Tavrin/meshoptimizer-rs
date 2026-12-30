"""Print medians and observed ranges from an intact paired CSV, using Python 3."""
import csv
import statistics
import sys

CASES = {
    "terrain": ("meshoptimizer-rs", "meshopt"),
    "rasterize": ("navmesh-rs", "rerecast"),
    "ascii_fbx": ("fbx-rs", "ufbx"),
    **{f"{kind}_{preset}": ("texture-compressor", "intel_tex_2")
       for kind in ("opaque", "alpha") for preset in ("fast", "quality")},
}


def summarize(stream):
    times = {}
    metrics = {}
    for row in csv.DictReader(stream):
        case, crate = row["case"], row["crate"]
        key = case, crate
        pair = int(row["pair"])
        if pair not in range(9) or CASES[case].index(crate) != (int(row["order"]) + pair) % 2:
            raise ValueError(f"invalid pair order for {key}")
        samples = times.setdefault(key, {})
        if pair in samples or int(row["ns"]) <= 0:
            raise ValueError(f"duplicate or invalid sample for {key}")
        samples[pair] = int(row["ns"]) / 1e6
        quality = tuple(row[k] for k in ("count", "metric_1", "value_1", "metric_2", "value_2"))
        if quality != metrics.setdefault(key, quality):
            raise ValueError(f"unstable output metrics for {key}")

    print("| Workload | Crate | Median ms | Min–max ms | Output count | Output checks |")
    print("|---|---|---:|---:|---:|---|")
    for case, names in CASES.items():
        for crate in names:
            samples = times.get((case, crate), {})
            if set(samples) != set(range(9)):
                raise ValueError(f"incomplete series for {case} and {crate}")
            values = list(samples.values())
            count, m, x, n, y = metrics[case, crate]
            print(f"| {case} | {crate} | {statistics.median(values):.3f} | "
                  f"{min(values):.3f}–{max(values):.3f} | {count} | {m} {x}, {n} {y} |")


if __name__ == "__main__":
    summarize(sys.stdin)
