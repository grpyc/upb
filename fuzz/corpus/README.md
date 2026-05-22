# Fuzz seed corpora

Tiny hand-rolled seeds per target. libfuzzer mutates aggressively from
any starting point — the seeds just give the fuzzer a head start with
known-good wire bytes so it doesn't spend the first few hundred
iterations rediscovering "what does a valid varint look like".

All seeds were hand-constructed by writing wire-format bytes directly;
no external tools (`protoc`, throwaway Rust binary, etc.) involved.

## `decode/` — target: `upb_test.repeated_and_map.HasRepeated`

Schema (from `tests/fixtures/repeated_and_map.proto`):

```proto
message HasRepeated {
  repeated int32 ints = 1;     // packed by default in proto3
  repeated string strings = 2;
  map<string, int32> by_name = 3;
}
```

| file | bytes (hex) | meaning |
|---|---|---|
| `seed_empty` | (zero bytes) | valid empty `HasRepeated` |
| `seed_repeated_one_int` | `0a 01 01` | tag=(1<<3)\|2 (packed repeated), len=1, value=varint(1) → `ints=[1]` |
| `seed_repeated_one_string` | `12 05 68 65 6c 6c 6f` | tag=(2<<3)\|2, len=5, `"hello"` → `strings=["hello"]` |

## `roundtrip/` — target: `upb_test.simple.Scalars`

Schema (from `tests/fixtures/simple.proto`):

```proto
message Scalars {
  int32 i32 = 1;  int64 i64 = 2;  uint32 u32 = 3;  uint64 u64 = 4;
  float f32 = 5;  double f64 = 6; bool b = 7;
  string s = 8;   bytes by = 9;
}
```

| file | bytes (hex) | meaning |
|---|---|---|
| `seed_empty` | (zero bytes) | empty `Scalars` — also exercises the empty path through encode |
| `seed_i32_one` | `08 01` | tag=(1<<3)\|0 (varint), value=1 → `i32=1` |
| `seed_string_a` | `42 01 61` | tag=(8<<3)\|2 (length-delimited), len=1, `"a"` → `s="a"` |

We deliberately stick to `Scalars` (no maps) for the roundtrip target
because upb's map iteration order is implementation-defined; re-encoding
a map can produce a different byte sequence even though semantics are
preserved. Map-bearing messages would fail the bijectivity assertion
spuriously. See `tests/roundtrip.rs::encode_then_decode_then_encode_is_bijective_for_non_map_message`
which calls this out explicitly.

## `mini_descriptor/` — target: `DefPool::add_serialized_set`

| file | bytes | meaning |
|---|---|---|
| `seed_simple_fds` | copy of `tests/fixtures/simple.fds` | known-good `FileDescriptorSet` — sanity-check that the builder accepts valid input |
| `seed_empty` | (zero bytes) | exercises the early-exit path (`add_serialized_set` rejects "no files" with `Error::PoolAdd`) |

The mini-descriptor target's goal is to fuzz the long path through
`upb_DefPool_AddFile → upb_MiniTable_Build`. Starting from a real
`FileDescriptorSet` gives libfuzzer something it can systematically
corrupt — a single bit-flip in a field-number varint is far more
interesting to the builder than random Gaussian noise.
