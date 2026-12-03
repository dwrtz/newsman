"""Compile Apple's published relay egress ranges into sorted, inclusive address intervals."""
import csv
import ipaddress
import sys
from pathlib import Path

target = Path(__file__).resolve().parents[1] / "data"
with Path(sys.argv[1]).open() as source:
    networks = {ipaddress.ip_network(row[0]) for row in csv.reader(source) if row}
for version, width in [(4, 4), (6, 16)]:
    intervals = []
    for start, end in sorted((int(n.network_address), int(n.broadcast_address))
                             for n in networks if n.version == version):
        if intervals and start <= intervals[-1][1] + 1:
            intervals[-1][1] = max(intervals[-1][1], end)
        else:
            intervals.append([start, end])
    if not intervals:
        raise ValueError(f"Missing IPv{version} ranges")
    (target / f"apple-relay-v{version}.bin").write_bytes(
        b"".join(value.to_bytes(width, "big") for interval in intervals for value in interval))
