# `tests/upstream/` — ports of upb's own `_test.cc` suite

This directory hosts the Rust translation of the C/C++ tests that ship
with the vendored `vendor/upb/` sources. Each ported test cites its
upstream source in a comment next to the `#[test]` so reviewers can
diff the Rust assertions against the upstream behaviour.

## Pinned upstream version

We are pinned to **upb `v3.28.3`** — see `/home/code/proj/upb/vendor/VERSION`.

## Layout

```
tests/upstream.rs                  ← single integration-test entry binary
tests/upstream/mod.rs              ← declares the per-category submodules
tests/upstream/arena.rs            ← ports of mem/arena_test.cc
tests/upstream/decode.rs           ← ports of wire/{decode.c, test_generated_code.cc}
tests/upstream/encode.rs           ← ports of wire/{encode.c, test_generated_code.cc}, message/utf8_test.cc
tests/upstream/message_compare.rs  ← spirit of message/compare_test.cc (semantics, not byte equality)
tests/upstream/reflection.rs       ← ports of reflection/internal/def_builder_test.cc, test/proto3_test.cc
```

The single integration binary (`tests/upstream.rs`) re-uses
`tests/common/mod.rs` via `#[path = "common/mod.rs"]`, exactly the way
`tests/roundtrip.rs` does, so the four fixture descriptor helpers
(`load_simple_pool`, `load_repeated_and_map_pool`,
`load_legacy_proto2_pool`, `load_wkt_users_pool`) are shared.

## Ported tests (by upstream name → our Rust function)

### `vendor/upb/mem/arena_test.cc`

| upstream | rust |
|---|---|
| `TEST(ArenaTest, ArenaFuse)` | `arena_new_returns_nonnull_and_fuses_with_a_peer` |
| `TEST(ArenaTest, FuseWithInitialBlock)` (self-fuse subset) | `arena_fuse_self_is_idempotent` |
| `TEST(ArenaTest, LargeAlloc)` (via a 100KB string field) | `arena_handles_large_allocations` |
| `TEST(ArenaTest, MaxBlockSize)` (via 600 small string allocations) | `arena_handles_many_small_allocations` |
| `test_arena_dropping_invalidates_messages` (compile-time invariant) | `message_survives_external_arena_arc_drop` (the positive corollary) |

### `vendor/upb/wire/decode.c` (exercised by `test/test_generated_code.cc`, `message/test.cc`, `message/utf8_test.cc`)

| upstream behaviour | rust |
|---|---|
| empty packed scalar decodes as empty array | `decode_empty_packed_int32_field_yields_empty_array` |
| invalid UTF-8 in proto3 string returns BadUtf8 | `decode_invalid_utf8_returns_bad_utf8` |
| `TEST(MessageTest, TestBadUTF8)` UTF-16 surrogate | `decode_utf8_surrogate_in_string_field_returns_err` (in `encode.rs`, decode-side) |
| overlong (>10-byte) varint returns Malformed | `decode_overlong_varint_returns_malformed` |
| truncated length-delimited returns Malformed | `decode_truncated_length_delimited_returns_malformed` |
| unknown field preservation through encode→decode→encode | `decode_preserves_unknown_field_round_trip` |
| truncate at every byte boundary, no panic | `decode_every_truncation_prefix_returns_typed_result` |
| proto3 accepts unpacked repeated scalars | `decode_accepts_unpacked_repeated_int32_in_proto3` |
| `test_decode_oneof_overwrite` (later wins, both directions) | `decode_oneof_later_wins_string_after_int`, `decode_oneof_later_wins_int_after_string` |
| fixed32 wire type decodes into float | `decode_fixed32_payload_into_float_field` |
| fixed64 wire type decodes into double | `decode_fixed64_payload_into_double_field` |
| large packed array decodes without crash | `decode_large_packed_int32_array` |
| int32 two's-complement negative value | `decode_int32_two_complement_negative` |
| uint64 max varint | `decode_uint64_max_round_trips` |
| unknown field numbers skipped, surrounding fields preserved | `decode_skips_unknown_field_numbers_around_known_one` |
| deeply nested length-delimited payload doesn't crash | `decode_pathologically_nested_payload_does_not_crash` |
| determinism: same bytes ⇒ same decoded fields | `decode_is_deterministic_given_the_same_input` |
| proto2 missing required without `CheckRequired` still decodes | `decode_proto2_with_missing_required_succeeds_by_default` |

### `vendor/upb/wire/encode.c` (exercised by `test/test_generated_code.cc`, `message/utf8_test.cc`)

| upstream behaviour | rust |
|---|---|
| proto3 packs repeated scalars by default | `encode_packed_repeated_proto3_is_smaller_than_unpacked_would_be` |
| `TEST(GeneratedCode, UTF8)` decode-side after invalid encode | `decode_invalid_utf8_in_proto3_string_field_returns_err` |
| `TEST(MessageTest, TestBadUTF8)` UTF-16 surrogate | `decode_utf8_surrogate_in_string_field_returns_err` |
| `TEST(GeneratedCode, Bytes)` bytes field accepts arbitrary bytes | `encode_arbitrary_bytes_value_round_trips` |
| empty proto3 message encodes to zero bytes | `encode_empty_proto3_message_is_zero_bytes` |
| proto2 optional with default not emitted when unset | `encode_proto2_optional_with_default_not_emitted_when_unset` |
| map encode succeeds + round-trips regardless of iteration order | `encode_map_succeeds_and_round_trips_with_any_iteration_order` |
| int32 negative uses two's-complement 10-byte varint | `encode_negative_int32_uses_long_varint_form` |
| i64::MIN round-trips | `encode_i64_min_round_trips` |
| u64::MAX round-trips | `encode_u64_max_round_trips` |
| float specials (±Inf, NaN) round-trip | `encode_float_special_values_round_trip` |
| `encode_into` clears previous buffer content | `encode_into_clears_previous_content` |

### `vendor/upb/message/compare_test.cc` (spirit only — `upb_Message_IsEqual` not yet wrapped)

| upstream invariant | rust |
|---|---|
| identical scalar messages encode identically | `identical_scalar_messages_encode_to_identical_bytes` |
| differing scalar values diverge on the wire | `differing_scalar_messages_encode_to_different_bytes` |
| repeated-field order is significant | `repeated_int32_with_different_orders_encodes_differently` |
| same repeated order ⇒ identical bytes | `repeated_int32_with_same_order_encodes_identically` |
| map equality is order-insensitive (field-by-field) | `maps_with_same_entries_compare_equal_field_by_field` |
| maps differing in values are not equal | `maps_with_same_keys_different_values_are_not_equal` |
| identical nested messages encode identically | `identical_nested_messages_encode_to_identical_bytes` |
| proto2 "set to default" ≠ "absent" | `proto2_set_to_zero_differs_from_absent` |

### `vendor/upb/reflection/internal/def_builder_test.cc` + `test/proto3_test.cc`

| upstream behaviour | rust |
|---|---|
| `TEST(Proto3Test, SyntheticOneofExtension)` field count matches schema | `message_def_field_count_matches_schema` |
| `find_message` returns null/None for missing names | `def_pool_find_message_returns_none_for_missing` |
| `add_serialized_file` rejects garbage cleanly | `add_serialized_file_rejects_garbage` |
| `add_serialized_set` rejects empty input cleanly | `add_serialized_set_rejects_empty_input` |
| field lookup is snake_case-exact (no camelCase fallback) | `field_by_name_is_snake_case_only` |
| `MessageSubDef` resolves correctly for message fields | `field_def_message_subtype_returns_correct_def` |
| `field_by_number` round-trips with `field_by_name` | `field_by_number_round_trips_with_by_name` |
| DefPool handles multi-file import graph (WKT) | `def_pool_handles_multi_file_import_graph` |
| `fields()` iterator matches `field_count()` in declaration order | `message_def_fields_iterator_matches_field_count` |
| proto2 file with extension declarations loads OK | `proto2_file_with_extensions_loads_without_error` |

## Intentionally skipped upstream tests

These tests appear in `vendor/upb/`'s suite but were skipped because
they fall outside the safe wrapper's exposed surface. We list the
upstream test name + source file + reason so a future agent extending
`src/` knows what to add coverage for:

| upstream | file | reason |
|---|---|---|
| `TEST(ArenaTest, Contains)` | `mem/arena_test.cc` | calls `UPB_PRIVATE(_upb_Arena_Contains)` — private API |
| `TEST(ArenaTest, FuzzSingleThreaded)` | `mem/arena_test.cc` | time-bounded fuzz loop; not deterministic; conformance / cargo-fuzz territory |
| `TEST(ArenaTest, FuzzFuseFreeRace)` | `mem/arena_test.cc` | multi-threaded; our `Arena` is `!Send + !Sync` by design |
| `TEST(ArenaTest, FuzzFuseFuseRace)` | `mem/arena_test.cc` | same |
| `TEST(ArenaTest, FuzzFuseIncRefCountRace)` | `mem/arena_test.cc` | same |
| `TEST(ArenaTest, ArenaIncRef)` | `mem/arena_test.cc` | calls `upb_Arena_IncRefFor` / `DebugRefCount` — not exposed |
| `TEST(ArenaTest, IncRefCountShouldFailForInitialBlock)` | `mem/arena_test.cc` | requires `upb_Arena_Init` with caller buffer — not exposed |
| `TEST(GeneratedCode, Extensions)`, MessageSet variants | `message/test.cc` | extension registry not yet exposed in safe API |
| `TEST(MessageTest, Freeze)` | `message/test.cc` | `upb_Message_Freeze` not yet exposed |
| `TEST(MessageTest, MaxRequiredFields)` | `message/test.cc` | uses `kUpb_EncodeOption_CheckRequired` (we always pass options=0) |
| `TEST(MessageTest, DecodeRequiredFields...)` | `message/test.cc` | requires `kUpb_DecodeOption_CheckRequired` exposure |
| `TEST(GeneratedCode, DeepCloneMessage...)` | `message/copy_test.cc` | `upb_Message_DeepClone` not wrapped — see `DESIGN.md` Phase 2 |
| `TEST(MapTest, DeleteRegression)` | `message/map_test.cc` | exposes the out-value of `upb_Map_Delete` (we discard it on the safe API) |
| `TEST(ArrayTest, Resize)` | `message/array_test.cc` | `upb_Array_Resize` to grow/shrink not exposed on the safe `RepeatedField` |
| `vendor/upb/wire/eps_copy_input_stream_test.cc` | wire stream impl | tests internal streaming buffer — fully private |
| `vendor/upb/json/{decode,encode}_test.cc` | json | JSON codec not exposed |
| `vendor/upb/text/encode_debug_test.cc` | text format | text format codec not exposed |
| `vendor/upb/io/*_test.cc` | io | I/O subsystem not exposed |
| `vendor/upb/mini_table/compat_test.cc` | mini_table | mini-table build/edit not exposed |
| `vendor/upb/util/def_to_proto*` | util | descriptor.proto generation not exposed |
| `vendor/upb/util/required_fields_test.cc` | util | `kUpb_*_CheckRequired` paths not exposed |
| `vendor/upb/test/editions_test.cc` | editions | editions support tracked separately |
| `vendor/upb/test/length_prefixed_test.cc` | length-prefix | `upb_DecodeLengthPrefixed` not exposed |
| `vendor/upb/test/test_cpp.cc` | C++ helpers | exercises C++ `upb::` API, irrelevant in Rust |
| `vendor/upb/test/test_generated_code.cc` (`Extension`/`MessageSet`) | generated | extension registry not yet exposed |
| `vendor/upb/reflection/internal/def_builder_test.cc` (most) | def builder | tests `_upb_DefBuilder_*` private internals |
| `vendor/upb/message/promote_test.cc` | promote | `upb_Message_PromoteUnknownToExtension` not exposed |
| `vendor/upb/message/merge_test.cc` | merge | `upb_Message_MergeFrom` not exposed |
| `vendor/upb/lex/*` | lexer | textformat lexer not exposed |
| `vendor/upb/mini_descriptor/internal/encode_test.cc` | mini-desc encoder | private; tested via mini-table fuzzing instead |

## Behaviour gaps discovered while porting

While writing these tests we noticed a few things that would benefit
from a follow-up agent extending the safe API:

1. **`upb_Message_IsEqual` not exposed.** This forces us to test
   equality via field-by-field accessor comparison or byte equality of
   the encode output. Wrapping `upb::message::is_equal(&a, &b)` would
   let us port the `compare_test.cc` suite literally.
2. **No `decode` option flag exposure.** `kUpb_DecodeOption_CheckRequired`
   and `kUpb_DecodeOption_AliasString` are useful enough to belong on a
   `DecodeOptions` builder. Same on the encode side
   (`kUpb_EncodeOption_*`).
3. **No `Arena::malloc`** in the safe API, so the "many allocations"
   upstream test had to be reformulated through a repeated-string field.
4. **No `upb_Array_Resize`** on `RepeatedField`. Currently we have
   `push`, `clear`, `iter`, `get` — no truncate or pre-grow. Upstream's
   `ArrayTest.Resize` exercises both directions.
5. **No `upb_Map_Delete` return-value** — our safe `MapField::remove`
   returns `bool` (presence), discarding the removed value. Some
   downstream code (e.g. upstream's `MapTest.DeleteRegression`) needs
   the popped value.
6. **Extension registry not exposed.** Required for porting the
   `MessageTest::Extensions` and `MessageTest::MessageSet` suites.
