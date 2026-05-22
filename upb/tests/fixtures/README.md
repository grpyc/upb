# tests/fixtures — vendored proto descriptors

This directory holds a handful of canonical `.proto` schemas plus their
pre-compiled `FileDescriptorSet` (`.fds`) bytes. The `.fds` blobs are
checked into the repo so that:

1. The crate's test suite has **no runtime `protoc` dependency**.
2. Fuzzing and conformance harnesses can `include_bytes!` the descriptors
   and feed them straight into `upb::DefPool::add_serialized_file`.
3. Reviewers can diff schemas as source, without trusting opaque blobs —
   the `.proto` is the source of truth, the `.fds` is generated.

## Files

| `.proto` | what it exercises |
|---|---|
| `simple.proto` | proto3 scalars + a nested-message field |
| `repeated_and_map.proto` | repeated, map, oneof |
| `legacy_proto2.proto` | proto2 required/optional/defaults/extensions |
| `wkt_users.proto` | imports Timestamp + Duration + Any |

The corresponding `.fds` file lives next to each `.proto`. The
`wkt_users.fds` blob bundles the transitive Well-Known-Type descriptors
(see the `--include_imports` flag below).

## Regeneration

You need a `protoc` on `$PATH`. Any reasonably recent release (>= 3.x)
will do; the fixtures were last regenerated with `libprotoc 3.21.12`.

From the repo root:

```sh
cd tests/fixtures

protoc --include_imports \
    --descriptor_set_out=simple.fds simple.proto

protoc --include_imports \
    --descriptor_set_out=repeated_and_map.fds repeated_and_map.proto

protoc --include_imports \
    --descriptor_set_out=legacy_proto2.fds legacy_proto2.proto

# wkt_users.proto imports google/protobuf/{timestamp,duration,any}.proto.
# Point -I at wherever those well-known-types live. On Debian/Ubuntu the
# `protobuf-compiler` package installs them under /usr/include.
protoc --include_imports \
    -I=. -I=/usr/include \
    --descriptor_set_out=wkt_users.fds wkt_users.proto
```

If your system lacks the Well-Known-Type protos:

```sh
sudo apt-get install protobuf-compiler   # Debian/Ubuntu
brew install protobuf                    # macOS
```

After regenerating, run `cargo test --test smoke` to confirm the new
descriptors still load through `upb::DefPool`.

## Stability

These descriptors are part of the test API. Adding fields is fine; do
NOT renumber, remove, or rename existing fields without updating every
test that pins to a specific tag number or name. Treat the schemas as
fixtures, not as evolving specs.
