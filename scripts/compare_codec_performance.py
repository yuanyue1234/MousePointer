import argparse
import statistics
import subprocess
import sys
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

from cursor_core.cursor_codec import is_ani_data, parse_ani, parse_cur_entries


def measure_python(inputs, iterations):
    count = 0
    start = time.perf_counter_ns()
    for _ in range(iterations):
        for data in inputs:
            count += len(parse_ani(data).frames if is_ani_data(data) else parse_cur_entries(data))
    return time.perf_counter_ns() - start, count


def main():
    parser = argparse.ArgumentParser(description="Compare legacy and Rust CUR/ANI metadata parsing.")
    parser.add_argument("--rust", type=Path, required=True, help="Path to the release codec_bench executable.")
    parser.add_argument("--iterations", type=int, default=5000)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("cursors", nargs="+", type=Path)
    args = parser.parse_args()
    if args.iterations < 1 or args.repeats < 1:
        parser.error("iterations and repeats must be positive")
    inputs = [path.read_bytes() for path in args.cursors]
    python_times = []
    rust_times = []
    for _ in range(args.repeats):
        python_ns, python_count = measure_python(inputs, args.iterations)
        rust_output = subprocess.check_output(
            [args.rust.resolve(), str(args.iterations), *args.cursors], text=True
        )
        rust_ns, rust_count = map(int, rust_output.split())
        if python_count != rust_count:
            parser.error(f"parser result counts differ: Python {python_count}, Rust {rust_count}")
        python_times.append(python_ns)
        rust_times.append(rust_ns)
    python_ms = statistics.median(python_times) / 1_000_000
    rust_ms = statistics.median(rust_times) / 1_000_000
    print(f"Python {python_ms:.2f} ms | Rust {rust_ms:.2f} ms | {python_ms / rust_ms:.2f}x")


if __name__ == "__main__":
    main()
