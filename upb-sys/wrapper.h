// wrapper.h — single bindgen entry-point for the upb crate.
//
// bindgen reads this file once and walks the include graph to discover
// every upb_* symbol we need. Add a new header here when a wrapper
// module needs symbols that aren't reachable from these roots yet, then
// rerun cargo build.

#ifndef UPB_RS_WRAPPER_H
#define UPB_RS_WRAPPER_H

// Arenas — bulk allocator under every Message.
#include "upb/mem/arena.h"
#include "upb/mem/alloc.h"

// Status / error reporting.
#include "upb/base/status.h"
#include "upb/base/string_view.h"
#include "upb/base/descriptor_constants.h"

// Mini-tables — the packed per-field descriptor format that drives
// upb's table-driven encoder/decoder.
#include "upb/mini_table/message.h"
#include "upb/mini_table/extension_registry.h"

// Mini-descriptor runtime builder — used by reflection layer to
// convert serialized descriptors into MiniTables on the fly.
#include "upb/mini_descriptor/build_enum.h"
#include "upb/mini_descriptor/decode.h"
#include "upb/mini_descriptor/link.h"

// Wire format — encode / decode entry points.
#include "upb/wire/decode.h"
#include "upb/wire/encode.h"

// Messages — runtime value type + reflective field accessors.
#include "upb/message/message.h"
#include "upb/message/accessors.h"
#include "upb/message/array.h"
#include "upb/message/map.h"
#include "upb/message/value.h"
#include "upb/message/compare.h"
#include "upb/message/copy.h"
#include "upb/message/merge.h"

// Reflection — DefPool + MessageDef/FieldDef/EnumDef.
#include "upb/reflection/def.h"
#include "upb/reflection/def_pool.h"
#include "upb/reflection/message.h"

#endif  // UPB_RS_WRAPPER_H
