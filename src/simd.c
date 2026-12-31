/* Process only complete unaligned blocks. Never read unused capacity or the
   text terminator. Every other target uses the same scalar tail. */
#if defined(__aarch64__) && !defined(KEEL_SCALAR)
#include <arm_neon.h>
#define K_NEON 1
#elif defined(__SSE2__) && !defined(KEEL_SCALAR)
#include <emmintrin.h>
#define K_SSE2 1
#endif
static int64_t k_count_byte(KText text, int64_t value, size_t at) {
    if (value < 0 || value > 255) k_fail("byte_range", at);
    size_t i = 0;
    int64_t count = 0;
    const uint8_t *p = (const uint8_t *)text.ptr;
#if K_NEON
    uint8x16_t needle = vdupq_n_u8((uint8_t)value);
    for (; text.len-i >= 16; i+=16) {
        uint8x16_t eq = vceqq_u8(vld1q_u8(p+i), needle);
        count += vaddvq_u8(vshrq_n_u8(eq, 7));
    }
#elif K_SSE2
    __m128i needle = _mm_set1_epi8((char)value);
    for (; text.len-i >= 16; i+=16) {
        __m128i eq = _mm_cmpeq_epi8(_mm_loadu_si128((const __m128i *)(p+i)), needle);
        count += __builtin_popcount((unsigned)_mm_movemask_epi8(eq));
    }
#endif
    for (; i < text.len; ++i) count += p[i] == value;
    return count;
}
static int64_t k_list_count(KList list, int64_t value) {
    size_t i = 0;
    int64_t count = 0;
#if K_NEON
    int64x2_t needle = vdupq_n_s64(value);
    for (; list.len-i >= 2; i+=2) {
        uint64x2_t eq = vceqq_s64(vld1q_s64(list.ptr+i), needle);
        count += (int64_t)vaddvq_u64(vshrq_n_u64(eq, 63));
    }
#elif K_SSE2
    __m128i needle = _mm_set1_epi64x(value);
    for (; list.len-i >= 2; i+=2) {
        __m128i eq = _mm_cmpeq_epi32(_mm_loadu_si128((const __m128i *)(list.ptr+i)), needle);
        unsigned mask = (unsigned)_mm_movemask_epi8(eq);
        count += ((mask & 255) == 255) + ((mask & 65280) == 65280);
    }
#endif
    for (; i < list.len; ++i) count += list.ptr[i] == value;
    return count;
}
