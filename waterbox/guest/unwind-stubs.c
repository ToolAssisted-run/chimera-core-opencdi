/* Inert unwind stubs for panic=abort Rust guest images.
 * Rust std retains personality/backtrace references to _Unwind_* that never run
 * under panic=abort; supplying large-model stubs avoids pulling the host's
 * small-model glibc libgcc_eh into the guest link. */
#include <stdlib.h>
#define STUB(name) void name(void) { abort(); }
STUB(_Unwind_GetIP)
STUB(_Unwind_GetIPInfo)
STUB(_Unwind_SetIP)
STUB(_Unwind_GetGR)
STUB(_Unwind_SetGR)
STUB(_Unwind_GetLanguageSpecificData)
STUB(_Unwind_GetRegionStart)
STUB(_Unwind_GetTextRelBase)
STUB(_Unwind_GetDataRelBase)
STUB(_Unwind_GetCFA)
STUB(_Unwind_Backtrace)
STUB(_Unwind_FindEnclosingFunction)
STUB(_Unwind_Resume)
STUB(_Unwind_RaiseException)
STUB(_Unwind_DeleteException)
STUB(_Unwind_Resume_or_Rethrow)
STUB(_Unwind_ForcedUnwind)
