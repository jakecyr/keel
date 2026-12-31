/* Trusted v0 host runtime. POSIX + GCC/Clang overflow builtins. */
#define _DARWIN_C_SOURCE 1
#define _POSIX_C_SOURCE 200809L
#include <stdbool.h>
#include <stdint.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <errno.h>
#include <signal.h>
#include <unistd.h>
#ifndef KEEL_CORE_ONLY
#include <sys/socket.h>
#include <sys/time.h>
#include <netinet/in.h>
#include <fcntl.h>
#include <poll.h>
#endif

/* Keep external linkage for the entire generated call graph. Apple Clang
   21 otherwise eliminates a necessary range check when specializing a
   private callee of a worker (see the packages regression test). */
#define K_LINK __attribute__((visibility("hidden")))
/* Split compilation defines shared state in the driver only. */
#if defined(KEEL_UNIT)
#define K_GLOBAL extern
#define K_INIT(value)
#elif defined(KEEL_DRIVER)
#define K_GLOBAL
#define K_INIT(value) = value
#else
#define K_GLOBAL static
#define K_INIT(value) = value
#endif
/* KEEL_COUNTERS */
#ifndef K_HIT
#define K_HIT(i) ((void)0)
#define K_PROFILE_START() ((void)0)
#endif
typedef struct { const char *ptr; size_t len; bool owned; } KText;
K_GLOBAL bool k_has_value K_INIT(false);
K_GLOBAL int64_t k_case_value K_INIT(0);
K_GLOBAL const char *k_net_permission K_INIT(NULL);
K_GLOBAL bool k_stdout_permission K_INIT(false);
static void k_fail(const char *kind, size_t offset) {
    fprintf(stderr, "{\"kind\":\"%s\",\"offset\":%zu,\"has_value\":%s,\"value\":%" PRId64 "}\n", kind, offset, k_has_value ? "true" : "false", k_case_value);
    exit(strcmp(kind, "hole_reached") == 0 ? 3 : 1);
}
static int64_t k_narrow(int64_t x,int64_t lo,int64_t hi,size_t at) {
    if (x < lo || x > hi) k_fail("overflow",at);
    return x;
}
static double k_float(double x,size_t at) {
    if (!__builtin_isfinite(x)) k_fail("overflow",at);
    return x;
}
static double k_from_integer(int64_t x) { return (double)x; }
static int64_t k_truncate(double x,size_t at) {
    if (x < -0x1p63 || x >= 0x1p63) k_fail("overflow",at);
    return (int64_t)x;
}
static int64_t k_float_bits(double x) {
    int64_t bits;
    _Static_assert(sizeof(bits)==sizeof(x),"Keel needs binary64 doubles");
    memcpy(&bits,&x,sizeof(x));
    return bits;
}
static int64_t k_byte_at(KText t,int64_t index,size_t at) {
    if (index < 0 || (uint64_t)index >= t.len) k_fail("bounds",at);
    return (unsigned char)t.ptr[index];
}
static int64_t k_byte_sum(KText t,int64_t start,int64_t end,size_t at) {
    if (start < 0 || start > end || (uint64_t)end > t.len) k_fail("bounds",at);
    uint64_t sum=0;
    for (int64_t i=start;i<end;++i) sum+=(unsigned char)t.ptr[i];
    if (sum > INT64_MAX) k_fail("overflow",at);
    return (int64_t)sum;
}
/* Only test workers call this. Never interpolate a program string into a report. */
static void k_operand(int type, int64_t n) {
    switch (type) {
    case 0: fprintf(stderr, "%" PRId64, n); break;
    case 1: fputs(n ? "true" : "false", stderr); break;
    case 2: fprintf(stderr, "{\"redacted\":true,\"bytes\":%" PRId64 "}", n); break;
    case 3: fprintf(stderr, "{\"length\":%" PRId64 "}", n); break;
    case 4: fputs(n ? "\"Some\"" : "\"None\"", stderr); break;
    case 5: fputs(n ? "\"Ok\"" : "\"Err\"", stderr); break;
    case 6: { double x; memcpy(&x,&n,sizeof(x)); fprintf(stderr,"%.17g",x); break; }
    default: fputs("null", stderr);
    }
}
static void k_comparison_failure(const char *kind, size_t offset, const char *op, int type, int64_t a, int64_t b) {
    fprintf(stderr, "{\"kind\":\"%s\",\"offset\":%zu,\"has_value\":%s,\"value\":%" PRId64
            ",\"comparison\":{\"operator\":\"%s\",\"actual\":", kind, offset, k_has_value ? "true" : "false", k_case_value, op);
    k_operand(type, a);
    fputs(",\"expected\":", stderr);
    k_operand(type, b);
    fputs("}}\n", stderr);
    exit(1);
}
static void k_drop(KText *text) { if (text->owned) free((void *)text->ptr); *text = (KText){0}; }
static KText k_move(KText *text) { KText result = *text; *text = (KText){0}; return result; }
static KText k_alloc(size_t len) {
    if (len == SIZE_MAX) k_fail("allocation_limit", 0);
    char *ptr = malloc(len + 1); if (!ptr) k_fail("allocation_failed", 0); ptr[len] = 0;
    return (KText){ptr, len, true};
}
static KText k_clone(KText input) { KText out = k_alloc(input.len); if (input.len) memcpy((void *)out.ptr, input.ptr, input.len); return out; }
static KText k_concat(KText a, KText b) {
    if (a.len > SIZE_MAX - b.len) k_fail("allocation_limit", 0);
    KText out = k_alloc(a.len + b.len);
    if (a.len) memcpy((void *)out.ptr, a.ptr, a.len);
    if (b.len) memcpy((char *)out.ptr + a.len, b.ptr, b.len); return out;
}
static bool k_equal(KText a, KText b) { return a.len == b.len && (!a.len || memcmp(a.ptr, b.ptr, a.len) == 0); }
static int64_t k_len(KText text) { if (text.len > INT64_MAX) k_fail("overflow", 0); return (int64_t)text.len; }
static KText k_from_int(int64_t value) { char buf[32]; int n = snprintf(buf, sizeof(buf), "%" PRId64, value); return k_clone((KText){buf, (size_t)n, false}); }
static void k_println(KText text) { if (!k_stdout_permission) k_fail("permission_denied_stdout", 0); fwrite(text.ptr, 1, text.len, stdout); putchar('\n'); }
static int64_t k_add(int64_t a, int64_t b, size_t at) { int64_t out; if (__builtin_add_overflow(a,b,&out)) k_fail("overflow", at); return out; }
static int64_t k_sub(int64_t a, int64_t b, size_t at) { int64_t out; if (__builtin_sub_overflow(a,b,&out)) k_fail("overflow", at); return out; }
static int64_t k_mul(int64_t a, int64_t b, size_t at) { int64_t out; if (__builtin_mul_overflow(a,b,&out)) k_fail("overflow", at); return out; }
static int64_t k_div(int64_t a, int64_t b, size_t at) { if (!b) k_fail("division_by_zero", at); if (a == INT64_MIN && b == -1) k_fail("overflow", at); return a / b; }
static int64_t k_rem(int64_t a, int64_t b, size_t at) { if (!b) k_fail("division_by_zero", at); if (a == INT64_MIN && b == -1) k_fail("overflow", at); return a % b; }
/* Explicit owned containers; no implicit cloning. */
typedef struct { int64_t *ptr; size_t len; size_t cap; } KList;
typedef struct { bool some; int64_t value; } KOption;
typedef struct { bool ok; int64_t value; KText error; } KResult;
static KList k_list_new(void) { return (KList){0}; }
static void k_list_drop(KList *list) { free(list->ptr); *list = (KList){0}; }
static KList k_list_move(KList *list) { KList out = *list; *list = (KList){0}; return out; }
static void k_list_push(KList *list, int64_t value) {
    if (list->len >= INT64_MAX || list->len >= SIZE_MAX / sizeof(int64_t)) k_fail("allocation_limit", 0);
    if (list->len == list->cap) {
        size_t limit = SIZE_MAX / sizeof(int64_t);
        size_t cap = list->cap > limit / 2 ? limit : (list->cap ? list->cap * 2 : 8);
        int64_t *ptr = realloc(list->ptr, cap * sizeof(int64_t));
        if (!ptr) k_fail("allocation_failed", 0);
        list->ptr = ptr; list->cap = cap;
    }
    list->ptr[list->len++] = value;
}
static KList k_list_copy(const int64_t *values, size_t count) {
    KList out = {0};
    if (count) {
        if (count > SIZE_MAX / sizeof(int64_t)) k_fail("allocation_limit", 0);
        out.ptr = malloc(count * sizeof(int64_t));
        if (!out.ptr) k_fail("allocation_failed", 0);
        memcpy(out.ptr, values, count * sizeof(int64_t));
        out.len = count;
        out.cap = count;
    }
    return out;
}
static KList k_list_clone(KList list) { return k_list_copy(list.ptr, list.len); }
static int64_t k_list_len(KList list) { return (int64_t)list.len; }
static KOption k_some(int64_t value) { return (KOption){true, value}; }
static KOption k_none(void) { return (KOption){0}; }
static KOption k_list_get(KList list, int64_t index) { return index >= 0 && (uint64_t)index < list.len ? k_some(list.ptr[index]) : k_none(); }
static int64_t k_list_at(KList list, int64_t index, size_t at) { if (index < 0 || (uint64_t)index >= list.len) k_fail("bounds", at); return list.ptr[index]; }
static void k_list_set(KList *list, int64_t index, int64_t value, size_t at) { if (index < 0 || (uint64_t)index >= list->len) k_fail("bounds", at); list->ptr[index] = value; }
static int k_compare_int(const void *lhs, const void *rhs) {
    int64_t a = *(const int64_t *)lhs, b = *(const int64_t *)rhs;
    return (a > b) - (a < b);
}
static void k_list_sort(KList *list) {
    if (list->len > 1) qsort(list->ptr, list->len, sizeof(int64_t), k_compare_int);
}
static void k_list_reverse(KList *list) {
    for (size_t i = 0; i < list->len / 2; ++i) {
        size_t j = list->len - 1 - i;
        int64_t tmp = list->ptr[i];
        list->ptr[i] = list->ptr[j];
        list->ptr[j] = tmp;
    }
}
static int64_t k_list_lower_bound(KList list, int64_t value) {
    size_t lo = 0, hi = list.len;
    while (lo < hi) {
        size_t mid = lo + (hi - lo) / 2;
        if (list.ptr[mid] < value) lo = mid + 1;
        else hi = mid;
    }
    return (int64_t)lo;
}
static int64_t k_list_sum(KList list, size_t at) {
    int64_t sum = 0;
    for (size_t i = 0; i < list.len; ++i) sum = k_add(sum, list.ptr[i], at);
    return sum;
}
static bool k_list_contains(KList list, int64_t value) {
    /* Compare whole blocks without per-element branches so the C compiler
       can vectorize. Never read the uninitialized capacity past len. */
    size_t i = 0;
    for (; i < list.len && i < 4; ++i) if (list.ptr[i] == value) return true;
    while (list.len - i >= 16) {
        unsigned found = 0;
        for (size_t j = 0; j < 16; ++j) found |= (list.ptr[i + j] == value);
        if (found) return true;
        i += 16;
    }
    for (; i < list.len; ++i) if (list.ptr[i] == value) return true;
    return false;
}
static bool k_list_equal(KList a, KList b) { return a.len == b.len && (!a.len || memcmp(a.ptr, b.ptr, a.len * sizeof(int64_t)) == 0); }
static bool k_option_equal(KOption a, KOption b) { return a.some == b.some && (!a.some || a.value == b.value); }
static KResult k_ok(int64_t value) { return (KResult){true, value, {0}}; }
static KResult k_err(KText error) { return (KResult){false, 0, error}; }
static void k_result_drop(KResult *result) { k_drop(&result->error); *result = (KResult){0}; }
static KResult k_result_move(KResult *result) { KResult out = *result; *result = (KResult){0}; return out; }
static bool k_result_equal(KResult a, KResult b) { return a.ok == b.ok && (a.ok ? a.value == b.value : k_equal(a.error, b.error)); }
static KResult k_parse_int(KText text) {
    if (!text.len) return k_err((KText){"empty integer", 13, false});
    size_t i = 0; bool negative = text.ptr[0] == '-';
    if (negative) i++;
    if (i == text.len) return k_err((KText){"invalid integer", 15, false});
    uint64_t magnitude = 0, limit = negative ? (uint64_t)INT64_MAX + 1 : (uint64_t)INT64_MAX;
    for (; i < text.len; i++) {
        unsigned char c = (unsigned char)text.ptr[i];
        if (c < '0' || c > '9') return k_err((KText){"invalid integer", 15, false});
        unsigned digit = c - '0';
        if (magnitude > (limit - digit) / 10) return k_err((KText){"integer out of range", 20, false});
        magnitude = magnitude * 10 + digit;
    }
    return k_ok(negative ? (magnitude == (uint64_t)INT64_MAX + 1 ? INT64_MIN : -(int64_t)magnitude) : (int64_t)magnitude);
}
typedef struct { bool ok; KText value; KText error; } KTextResult;
static KTextResult k_text_ok(KText value) { return (KTextResult){true,value,{0}}; }
static KTextResult k_text_err(KText error) { return (KTextResult){false,{0},error}; }
static KTextResult k_text_error(const char *message) { return k_text_err((KText){message,strlen(message),false}); }
static void k_text_result_drop(KTextResult *r) { k_drop(&r->value); k_drop(&r->error); *r=(KTextResult){0}; }
static KTextResult k_text_result_move(KTextResult *r) { KTextResult out=*r; *r=(KTextResult){0}; return out; }
static bool k_text_result_equal(KTextResult a,KTextResult b) { return a.ok==b.ok && k_equal(a.ok?a.value:a.error,b.ok?b.value:b.error); }
/* Single-owner, bounded FIFO. A task wave publishes only after every
   worker joins. No mutable state crosses a thread boundary. */
typedef struct { KList storage; size_t head, len; bool closed; } KChannel;
static KChannel k_channel_new(int64_t cap, size_t at) {
    if (cap < 1 || cap > 65536) k_fail("channel_capacity",at);
    int64_t *data = calloc((size_t)cap,sizeof(int64_t));
    if (!data) k_fail("allocation_failed",at);
    return (KChannel){.storage={data,(size_t)cap,(size_t)cap}};
}
static void k_channel_drop(KChannel *q) { k_list_drop(&q->storage); *q=(KChannel){0}; }
static KChannel k_channel_move(KChannel *q) { KChannel out=*q; *q=(KChannel){0}; return out; }
static bool k_channel_send(KChannel *q, int64_t n) {
    if (q->closed || q->len == q->storage.len) return false;
    q->storage.ptr[(q->head + q->len) % q->storage.len] = n;
    q->len++;
    return true;
}
static KOption k_channel_receive(KChannel *q) {
    if (!q->len) return k_none();
    int64_t n = q->storage.ptr[q->head];
    q->head = (q->head+1) % q->storage.len;
    q->len--;
    return k_some(n);
}
static void k_channel_close(KChannel *q) { q->closed=true; }
static bool k_channel_closed(KChannel q) { return q.closed; }
static int64_t k_channel_len(KChannel q) { return (int64_t)q.len; }
static bool k_channel_equal(KChannel a,KChannel b) {
    if (a.closed!=b.closed || a.storage.len!=b.storage.len || a.len!=b.len) return false;
    while (a.len) if (k_channel_receive(&a).value!=k_channel_receive(&b).value) return false;
    return true;
}
#define k_drop(value) _Generic((value), KText*: k_drop, KChannel*: k_channel_drop, KList*: k_list_drop, KResult*: k_result_drop, KTextResult*: k_text_result_drop)(value)
#define k_move(value) _Generic((value), KText*: k_move, KChannel*: k_channel_move, KList*: k_list_move, KResult*: k_result_move, KTextResult*: k_text_result_move)(value)
static KText k_response(int64_t status, KText body) {
    if (status < 100 || status > 599) k_fail("invalid_http_status", 0);
    const char *reason = status == 200 ? "OK" : status == 404 ? "Not Found" : status == 405 ? "Method Not Allowed" : "Response";
    char header[256]; int n = snprintf(header, sizeof(header), "HTTP/1.1 %" PRId64 " %s\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: %zu\r\nConnection: close\r\n\r\n", status, reason, body.len);
    return k_concat((KText){header, (size_t)n, false}, body);
}
static int64_t k_status(KText response) {
    if (response.len < 12 || memcmp(response.ptr,"HTTP/1.1 ",9)) return 0;
    int64_t out = 0; for (size_t i=9; i<12; i++) { if (response.ptr[i] < '0' || response.ptr[i] > '9') return 0; out = out*10 + response.ptr[i]-'0'; } return out;
}
static KText k_body(KText response) {
    for (size_t i=0; i+4<=response.len; i++) if (memcmp(response.ptr+i,"\r\n\r\n",4)==0) return k_clone((KText){response.ptr+i+4,response.len-i-4,false});
    return k_alloc(0);
}
/* Shared bounded host helpers are defined in stdlib.c. */
#ifndef KEEL_CORE_ONLY
static int64_t k_millis(void);
static bool k_wait_fd(int fd, short events, int64_t deadline);
static bool k_utf8(KText text);
static bool k_send_all(int socket, KText data) {
    size_t sent = 0;
    int64_t deadline = k_millis() + 2000;
    while (sent < data.len) {
        if (!k_wait_fd(socket, POLLOUT, deadline)) return false;
        ssize_t n = send(socket, data.ptr + sent, data.len - sent, 0);
        if (n < 0 && (errno == EINTR || errno == EAGAIN || errno == EWOULDBLOCK)) continue;
        if (n <= 0) return false;
        sent += (size_t)n;
    }
    return true;
}
static void k_serve(int64_t port, KText (*handler)(KText)) {
    if (port < 1 || port > 65535) k_fail("invalid_port",0);
    char permission[64]; snprintf(permission,sizeof(permission),"127.0.0.1:%" PRId64,port);
    if (!k_net_permission || strcmp(permission,k_net_permission)) k_fail("permission_denied_net",0);
    signal(SIGPIPE,SIG_IGN);
    int server = socket(AF_INET,SOCK_STREAM,0); if (server<0) k_fail("socket_failed",0);
    int reuse = 1; setsockopt(server,SOL_SOCKET,SO_REUSEADDR,&reuse,sizeof(reuse));
    struct sockaddr_in addr = {0}; addr.sin_family=AF_INET; addr.sin_addr.s_addr=htonl(UINT32_C(0x7f000001)); addr.sin_port=htons((uint16_t)port);
    if (bind(server,(struct sockaddr *)&addr,sizeof(addr))<0 || listen(server,16)<0) { close(server); k_fail("listen_failed",0); }
    fprintf(stderr,"Keel listening on http://127.0.0.1:%" PRId64 "\n",port); fflush(stderr);
    for (;;) {
        int client = accept(server,NULL,NULL); if (client<0) { if(errno==EINTR) continue; close(server); k_fail("accept_failed",0); }
        int flags = fcntl(client, F_GETFL, 0);
        if (flags < 0 || fcntl(client, F_SETFL, flags | O_NONBLOCK) < 0) { close(client); continue; }
        int64_t deadline = k_millis() + 2000;
        char request[16385]; size_t used=0; bool complete=false;
        while (used < sizeof(request)-1) {
            if (!k_wait_fd(client, POLLIN, deadline)) break;
            ssize_t n=recv(client,request+used,sizeof(request)-1-used,0);
            if(n<0 && (errno==EINTR || errno==EAGAIN || errno==EWOULDBLOCK)) continue;
            if(n<=0) break;
            if(memchr(request+used,0,(size_t)n)) break;
            used+=(size_t)n; request[used]=0;
            if(strstr(request,"\r\n\r\n")) { complete=true; break; }
        }
        KText response={0};
        if (!complete) response=k_response(400,(KText){"incomplete or oversized request\n",32,false});
        else {
            char *space=memchr(request,' ',used); char *line=strstr(request,"\r\n");
            char *end=space ? memchr(space+1,' ',used-(size_t)(space+1-request)) : NULL;
            bool valid=space && end && line && end<line && end>space+1 && space[1]=='/' && (size_t)(line-end)==9 && (!memcmp(end+1,"HTTP/1.1",8) || !memcmp(end+1,"HTTP/1.0",8));
            if (valid) {
                KText target = {space + 1, (size_t)(end - space - 1), false};
                valid = k_utf8(target);
                for (size_t i = 0; i < target.len; i++) {
                    unsigned char c = (unsigned char)target.ptr[i];
                    if (c <= 32 || c == 127 || c == '#') valid = false;
                }
            }
            if(!valid) response=k_response(400,(KText){"bad request\n",12,false});
            else if(space-request!=3 || memcmp(request,"GET",3)) response=k_response(405,(KText){"GET only\n",9,false});
            else { char *query=memchr(space+1,'?',(size_t)(end-space-1)); if(query) end=query; response=handler((KText){space+1,(size_t)(end-space-1),false}); }
        }
        k_send_all(client,response); k_drop(&response); close(client);
    }
}
#endif
static uint64_t k_random(uint64_t *state) { uint64_t x=*state; x^=x<<13; x^=x>>7; x^=x<<17; return *state=x; }
static int64_t k_generate(uint64_t *state, size_t i, int64_t min, int64_t max) {
    if(i==0) return min; if(i==1) return max;
    int64_t edges[3]={0,-1,1}; if(i>=2 && i<5 && edges[i-2]>=min && edges[i-2]<=max) return edges[i-2];
    __uint128_t width=(__uint128_t)((__int128)max-(__int128)min)+1;
    return (int64_t)((__int128)min+(__int128)((__uint128_t)k_random(state)%width));
}
