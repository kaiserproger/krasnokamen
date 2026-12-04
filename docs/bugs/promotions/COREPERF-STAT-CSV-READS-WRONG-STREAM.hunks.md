# Perf counter receipt: stream reversal

Production pre-image: `94ab1fda59ab76a2b19c722d68446d7f45cc60c5:tools/coreperf/profiles.py`. The patch contains all three production hunks: the `perf stat` subprocess descriptor at 1592, its wait and terminate reads at 1607, and CSV parsing at 1623. It restores the old stdout parser without changing process or counter inputs. The Python tests retain their stderr-producing child in both runs.

The old reader rejects the available event; the restored reader reports 900 fills over 300 residents and 2 seconds. The separate uncounted/multiplexed trace must not report a fills-per-resident value. This is a stream and receipt check, not evidence about the cost of region attribution.
