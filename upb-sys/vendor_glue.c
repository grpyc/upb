// vendor_glue.c — single translation unit that exports the header-only
// inline helpers (UPB_API_INLINE) as ordinary symbols so the Rust FFI
// has something to link against.
//
// upb's pattern (mirrored from upstream's `rust/upb/upb_api.c`): every
// other TU compiles with UPB_API_INLINE meaning `static __inline__`
// (definition inlined, no external symbol). This single TU compiles
// with UPB_BUILD_API defined, which makes UPB_API_INLINE mean
// UPB_EXPORT (definition emitted as a regular exported function).
//
// Result: exactly one external definition of each inline helper —
// linker is happy, Rust FFI resolves.

#include <stddef.h>

#define UPB_BUILD_API

// go/keep-sorted start
#include "upb/mem/arena.h"           // IWYU pragma: keep
#include "upb/message/accessors.h"   // IWYU pragma: keep
#include "upb/message/array.h"       // IWYU pragma: keep
#include "upb/message/compare.h"     // IWYU pragma: keep
#include "upb/message/copy.h"        // IWYU pragma: keep
#include "upb/message/map.h"         // IWYU pragma: keep
#include "upb/message/merge.h"       // IWYU pragma: keep
#include "upb/mini_table/message.h"  // IWYU pragma: keep
// go/keep-sorted end

// Constant that upstream's rust glue exports too; harmless extra.
const size_t upb_rs_kUpb_Map_Begin = (size_t)kUpb_Map_Begin;
