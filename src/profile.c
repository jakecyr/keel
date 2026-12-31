/* Included only for instrumented native applications. Count requests by
   the trusted runtime, excluding allocations inside external libraries. */
#include <stdatomic.h>
K_GLOBAL _Atomic uint64_t k_allocations, k_requested;
K_GLOBAL _Atomic uint64_t k_calls[KEEL_FUNCTION_COUNT];
static void k_count_allocation(size_t bytes) {
    atomic_fetch_add_explicit(&k_allocations, 1, memory_order_relaxed);
    atomic_fetch_add_explicit(&k_requested, bytes, memory_order_relaxed);
}
static void *k_profile_malloc(size_t size) {
    k_count_allocation(size);
    return malloc(size);
}
static void *k_profile_calloc(size_t count, size_t size) {
    k_count_allocation(count * size);
    return calloc(count, size);
}
static void *k_profile_realloc(void *ptr, size_t size) {
    k_count_allocation(size);
    return realloc(ptr, size);
}
static void k_profile_report(void) {
    static const char *names[] = KEEL_FUNCTION_NAMES;
    fprintf(stderr, "{\"profile\":{\"engine\":\"native\",\"allocation_requests\":%" PRIu64
            ",\"requested_bytes\":%" PRIu64 ",\"calls\":{", atomic_load(&k_allocations), atomic_load(&k_requested));
    for (size_t i=0; i<KEEL_FUNCTION_COUNT; i++)
        fprintf(stderr, "%s\"%s\":%" PRIu64, i ? "," : "", names[i], atomic_load(&k_calls[i]));
    fputs("}}}\n",stderr);
}
#define malloc(n) k_profile_malloc(n)
#define calloc(n,s) k_profile_calloc(n,s)
#define realloc(p,n) k_profile_realloc(p,n)
#define K_HIT(i) atomic_fetch_add_explicit(&k_calls[i], 1, memory_order_relaxed)
#define K_PROFILE_START() atexit(k_profile_report)
