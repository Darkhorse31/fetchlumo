# HTTP throughput and completion durability

The ranged downloader keeps the final payload `sync_all()` before saving the
complete checkpoint, removing the sidecar, or emitting `Completed`. Checksum
verification can overlap that flush after the disk writer has drained. Success
waits for both. The single-stream fallback also flushes the payload at completion.

Periodic checkpoints run on a blocking worker so storage latency does not delay
connection ramp-up. The worker coalesces queued snapshots and syncs the payload
before publishing the disk-confirmed cursors. The initial checkpoint syncs file
length metadata even when it claims zero bytes. The supervisor owns the sole
checkpoint sender and runs within the download future. When that future is
dropped, the sender is dropped, the network workers are aborted, and the disk
queue closes.
Periodic saves are skipped when the estimated time remaining drops below one
second. An interruption in that window can mean retransferring more bytes from
the last saved checkpoint.

## Historical Windows loopback measurements

The table uses median end-to-end CLI throughput in decimal MB/s for a 256 MiB
payload. The saved comparison contains eight timed runs per cell after warm-up.
The harness verified the expected SHA-256 on every run.

| Build comparison | Server | Baseline MB/s | Candidate MB/s | Change |
| --- | --- | ---: | ---: | ---: |
| Candidate with completion sync | Capped | 76.50 | 75.41 | −1.4% |
| Candidate with completion sync | Unlimited | 546.09 | 307.79 | −43.6% |
| Candidate with completion sync removed for one experiment | Capped | 75.29 | 75.84 | +0.7% |
| Candidate with completion sync removed for one experiment | Unlimited | 358.37 | 493.89 | +37.0% |

The first two rows were recomputed from the saved measurements and match the
original comparison. [Per-run measurements](evidence/sprint19-http-perf/http-comparison-cursor/measurements.jsonl) ·
[Original comparison](evidence/sprint19-http-perf/http-comparison-cursor/comparison.json)

Two other comparisons show substantial variation, including unlimited baseline
medians of 387.17 and 161.12 MB/s. [First comparison](evidence/sprint19-http-perf/http-comparison/comparison.json) ·
[Second comparison](evidence/sprint19-http-perf/http-comparison-clean/comparison.json)

The last two rows come from the prior Cursor lab notes, which also
recorded roughly 0.1–1.4 s for a 256 MiB flush. Raw samples for that experiment
are unavailable. The baseline (`ea8bb905`) had no payload `sync_all()`. The
experiment indicates that the final flush can dominate a fast loopback run. The
historical CLI phase marks cannot quantify the flush in individual runs, and the
two sets of baselines differ enough to make subtracting the medians misleading.

## Benchmark reporting

`scripts/compare-http-release.py` records three measurements independently and
reports the median for each binary and server case.

| Measurement | Timing boundary |
| --- | --- |
| Transfer MB/s | From segmented transfer startup through the last queued payload write. Includes any contention from periodic checkpoints. |
| Completion sync seconds | Time spent in the final payload `sync_all()`. Checkpoint serialization and sidecar replacement follow this call. Checksum verification can overlap it. |
| End-to-end MB/s | From CLI launch through process exit. Includes startup, transfer, completion durability, and checksum verification. |

`scripts/http-benchmark.py` also records the transfer and final sync fields for
the headless benchmark. It divides newly transferred bytes by transfer seconds
for resumed runs. A single-stream transfer timer covers the successful request
and buffered writes through `flush()`. Both scripts enable the engine's existing
opt-in `JYROXA_TRACE` for the timing sample. Phase values from older binaries
without the timing line are `null`. The release comparison reports a transfer
verdict only when both binaries supply all timed samples. Its existing CLI exit
gate uses the separately labeled end-to-end result.

The rebuilt Windows CLI supplied all phase fields in a smoke test that used the
same binary for both labels. All 20 payloads matched the fixture hash, including
16 timed samples. Combined medians were 1,173.69 MB/s transfer, 0.506 s final
sync, and 257.10 MB/s end to end on unlimited. On capped they were 86.30 MB/s,
0.076 s, and 74.66 MB/s. The strict gate returned exit 1 because the second
label had lower end-to-end medians on this same-binary run.

## Release verification

| Suite | Passed | Failed | Ignored | Test time |
| --- | ---: | ---: | ---: | ---: |
| Checkpoint durability, including active download drop | 4 | 0 | 0 | 1.55 s |
| Checkpoint worker filter | 3 | 0 | 0 | 0.04 s |
| Core library, including checkpoint worker tests | 106 | 0 | 0 | 4.04 s |
| Main integration suite, excluding the separately run unlimited autotune case | 22 | 0 | 0 | 76.14 s |
| HTTP reliability | 15 | 0 | 0 | 0.60 s |
| Process restart | 1 | 0 | 1 | 12.68 s |
| Resource identity | 13 | 0 | 0 | 0.51 s |
| State validation | 4 | 0 | 0 | 0.29 s |
| Torrent metadata | 2 | 0 | 0 | 1.13 s |
| Unlimited autotune | 0 | 1 | 0 | 168.49 s |
| Unlimited autotune, traced rerun with 30-minute deadline | 1 | 0 | 0 | 156.89 s |

The restart test launches the ignored helper in a child process. The unlimited
autotune case makes 64 timed 256 MiB downloads per mode plus one warm-up per mode.
It moves 32.5 GiB in total, with a completion flush and an independent SHA-256
read per download. It finished all 130 downloads and checksums. The prior
120-second cap was shorter than the workload on this host. Both modes used one
connection throughout. The first run observed 264.05 MB/s for autotune and
278.59 MB/s for fixed, or 94.78% against the 97% requirement. The first five
timed rounds contributed 3.02 s of the 3.39 s wall-time gap. The remaining
59 rounds came in at 99.33%. The test verdict counts all 64 rounds.

The traced rerun again used one connection in both modes and passed at 313.62
vs 299.73 MB/s, or 104.64%. Median transfer time was 0.695 s autotuned and
0.723 s fixed. Median final sync time was 0.116 s autotuned and 0.119 s fixed,
with individual flushes ranging from 0.080 s to 0.899 s across the timed
samples. The outcome varied with wall-time samples at the same connection
count. The first run recorded wall time alone, so the phase breakdown is
available for the rerun.
