# Protobuf conformance runner

This directory implements **the subprocess half** of protobuf's official
cross-language conformance protocol. Google's `conformance_test_runner`
binary spawns ours, pipes thousands of `ConformanceRequest` messages
over our stdin, and expects a `ConformanceResponse` back on stdout for
each. The outcome is reported per-test against the upstream catalogue.

The runner crate lives in `runner.rs`; the bundled descriptor blobs
live under `fixtures/`; their original `.proto` sources live under
`protos/`; the regen helper lives under `scripts/`.

## What it does

The runner is wired as a `[[bin]]` named `conformance-runner` in the
root `Cargo.toml`. Build it with:

```sh
cargo build --release --bin conformance-runner
```

The resulting binary is at `target/release/conformance-runner`. It
implements the framing documented in
`conformance/conformance_test_runner.cc`:

> 1. tester sends 4-byte length N (little endian)
> 2. tester sends N bytes representing a ConformanceRequest proto
> 3. testee sends 4-byte length M (little endian)
> 4. testee sends M bytes representing a ConformanceResponse proto

…and loops until stdin hits EOF.

## What's supported / skipped

| Test category                     | Status                                                              |
| --------------------------------- | ------------------------------------------------------------------- |
| BINARY (proto2)                   | **Supported** — full wire-format roundtrip via `upb::decode/encode` |
| BINARY (proto3)                   | **Supported** — same                                                |
| BINARY (editions)                 | Skipped — descriptors not yet bundled                               |
| JSON parse                        | Skipped — `upb_JsonDecode` not yet exposed by the safe wrapper      |
| JSON serialise                    | Skipped — same                                                      |
| Text format                       | Skipped — same                                                      |
| JSPB                              | Skipped (Google-internal; opensource testees are expected to skip)  |
| `conformance.FailureSet` (bootstrap) | Handled as a regular request — returns an empty FailureSet      |

"Skipped" tests reply with `ConformanceResponse.skipped` so the upstream
runner records them as expected-skip rather than counting them as
failures.

## Running the conformance suite locally

You need protobuf's `conformance_test_runner` on disk. Two ways to get it:

### Option A — build from upstream protobuf with Bazel

```sh
git clone --depth 1 --branch v28.3 https://github.com/protocolbuffers/protobuf
cd protobuf
bazel build //conformance:conformance_test_runner
```

The binary lands at `bazel-bin/conformance/conformance_test_runner`.
That's the same path the GitHub Actions workflow
(`.github/workflows/conformance.yml`) uses.

### Option B — reuse one already on the machine

Anyone with a checked-out gRPC + Bazel build has one as a side effect.
On this developer's machine, for example:

```sh
$(find ~/.cache/bazel -name conformance_test_runner -type f | head -1) --version
```

### Invoke it

```sh
cd /path/to/upb
cargo build --release --bin conformance-runner

conformance_test_runner \
    --enforce_recommended \
    --failure_list tests/conformance/failure_list.txt \
    --output_dir target/conformance-output \
    target/release/conformance-runner
```

`failure_list.txt` is the list of test names we expect to fail
(intentional skips, known bugs). It starts empty; populate as the
test categories we don't yet handle bubble up. See
`conformance_test_runner.cc::ParseFailureList` for the file syntax —
basically `name [# optional message]`, blank lines and `#` comments.

## Regenerating the bundled descriptors

`fixtures/*.fds` are derived from `protos/*.proto`. The `.proto`s are
checked in so the repo never depends on `protoc` at build time; the
`.fds`s are checked in so end users never need `protoc` either.

Regenerate after upstream proto changes (a new vendored upb release, an
update to `test_messages_proto2.proto`, etc.):

```sh
tests/conformance/scripts/regen-fixtures.sh
```

The script requires `protoc` on `$PATH`. Any 3.x release works; the
current blobs were last regenerated with `libprotoc 3.21.12`. The
script writes descriptors with `--include_imports` so the Well-Known
Types (`google.protobuf.{Any,Timestamp,Duration,…}`) ride along with
the test messages and the pool can resolve every type without a
filesystem lookup.

## Layout

```
tests/conformance/
├── README.md                # this file
├── runner.rs                # the binary; one big stdin/stdout loop
├── failure_list.txt         # passed via --failure_list (empty by default)
├── protos/
│   ├── conformance.proto              # ConformanceRequest/Response framing
│   ├── test_messages_proto2.proto     # proto2 test messages
│   └── test_messages_proto3.proto     # proto3 test messages
├── fixtures/
│   ├── conformance.fds                # compiled from protos/conformance.proto
│   ├── test_messages_proto2.fds       # compiled with --include_imports
│   └── test_messages_proto3.fds       # compiled with --include_imports
└── scripts/
    └── regen-fixtures.sh   # protoc invocations for the three .fds files
```

## Hand-running a single request

For a smoke test without the full upstream harness, hand-encode a
ConformanceRequest and pipe it in:

```sh
python3 -c "
import struct, subprocess

# protobuf_payload=b'', requested_output_format=PROTOBUF(1),
# message_type='protobuf_test_messages.proto3.TestAllTypesProto3'
mt = b'protobuf_test_messages.proto3.TestAllTypesProto3'
req = b'\x0a\x00\x18\x01\x22' + bytes([len(mt)]) + mt
framed = struct.pack('<I', len(req)) + req

p = subprocess.run(['target/release/conformance-runner'], input=framed,
                   capture_output=True)
print('response bytes:', p.stdout.hex())
# Expected: 02 00 00 00 1a 00
#   length=2, then ConformanceResponse with protobuf_payload=b''
"
```
