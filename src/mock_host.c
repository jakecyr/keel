
/* Linked only into test workers. A case owns all seeded data. No fallback to
 * the host, even when a request has no matching fixture. */
typedef struct {
    KText key, value;
    bool present, denied;
} KMockEntry;
typedef struct {
    KText method, address, request, token, response;
    bool ok;
    size_t at;
} KMockReply;
typedef struct {
    bool fs, env, net, capture;
    KMockEntry files[128], vars[128];
    KMockReply replies[128];
    size_t nfiles, nvars, nreplies, next, bytes;
    KText output;
} KMockHost;
K_GLOBAL KMockHost k_mock;
static void k_mock_begin(bool fs, bool env, bool net, bool capture) {
    k_mock.fs = fs;
    k_mock.env = env;
    k_mock.net = net;
    k_mock.capture = capture;
}
static void k_mock_finish(void) {
    if (k_mock.next < k_mock.nreplies)
        k_fail("unused_network_reply", k_mock.replies[k_mock.next].at);
    for (size_t i = 0; i < k_mock.nfiles; ++i) {
        k_drop(&k_mock.files[i].key);
        k_drop(&k_mock.files[i].value);
    }
    for (size_t i = 0; i < k_mock.nvars; ++i) {
        k_drop(&k_mock.vars[i].key);
        k_drop(&k_mock.vars[i].value);
    }
    for (size_t i = 0; i < k_mock.nreplies; ++i) {
        KMockReply *r = &k_mock.replies[i];
        k_drop(&r->method); k_drop(&r->address); k_drop(&r->request);
        k_drop(&r->token); k_drop(&r->response);
    }
    k_drop(&k_mock.output);
    k_mock = (KMockHost){0};
}
static KText k_mock_copy(KText value, size_t at) {
    if (value.len > K_STD_LIMIT || value.len > 4 * K_STD_LIMIT - k_mock.bytes)
        k_fail("resource_limit", at);
    k_mock.bytes += value.len;
    return k_clone(value);
}
static KMockEntry *k_mock_find(bool env, KText name, bool create, size_t at) {
    if (env && !k_mock.env) k_fail("permission_denied_env", 0);
    if (!env && !k_mock.fs) k_fail(create ? "permission_denied_write" : "permission_denied_fs", 0);
    KMockEntry *entries = env ? k_mock.vars : k_mock.files;
    size_t *count = env ? &k_mock.nvars : &k_mock.nfiles;
    for (size_t i = 0; i < *count; ++i)
        if (k_equal(entries[i].key, name)) return &entries[i];
    if (!create) return NULL;
    if (*count == 128) k_fail("resource_limit", at);
    KMockEntry *entry = &entries[(*count)++];
    entry->key = k_mock_copy(name, at);
    return entry;
}
static void k_mock_store(KMockEntry *entry, KText value, size_t at) {
    k_drop(&entry->value);
    entry->value = k_mock_copy(value, at);
    entry->present = true;
}
static void k_mock_file(KText path, KText value, size_t at) {
    k_mock_store(k_mock_find(false, path, true, at), value, at);
}
static void k_mock_deny_write(KText path, size_t at) {
    k_mock_find(false, path, true, at)->denied = true;
}
static void k_mock_set_env(KText name, KText value, size_t at) {
    k_mock_store(k_mock_find(true, name, true, at), value, at);
}
static KTextResult k_mock_read_text(KText name, size_t at) {
    KMockEntry *entry = k_mock_find(false, name, false, at);
    return entry && entry->present ? k_text_ok(k_clone(entry->value)) : k_text_error("file read failed");
}
static KTextResult k_mock_env_get(KText name, size_t at) {
    KMockEntry *entry = k_mock_find(true, name, false, at);
    return entry && entry->present ? k_text_ok(k_clone(entry->value)) : k_text_error("environment variable not set");
}
static KResult k_mock_write_text(KText name, KText value, size_t at) {
    if (!k_mock.fs) k_fail("permission_denied_write", 0);
    if (!name.len || name.len > 4096 || !k_cstr(name) || value.len > K_STD_LIMIT)
        return k_err(K_TEXT("invalid write path or text exceeds 1 MiB"));
    KMockEntry *entry = k_mock_find(false, name, true, at);
    if (entry->denied) return k_err(K_TEXT("write denied"));
    k_mock_store(entry, value, at);
    return k_ok((int64_t)value.len);
}
static void k_mock_println(KText value, size_t at) {
    if (!k_mock.capture) k_fail("permission_denied_stdout", 0);
    if (value.len >= K_STD_LIMIT - k_mock.output.len) k_fail("resource_limit", at);
    size_t old = k_mock.output.len;
    size_t len = old + value.len + 1;
    char *buf = realloc((void *)k_mock.output.ptr, len + 1);
    if (!buf) k_fail("allocation_failed", at);
    if (value.len) memcpy(buf + old, value.ptr, value.len);
    buf[len - 1] = '\n'; buf[len] = 0;
    k_mock.output = (KText){buf, len, true};
}
static KText k_mock_stdout(size_t at) {
    if (!k_mock.capture) k_fail("permission_denied_stdout", at);
    return k_clone(k_mock.output);
}

static void k_mock_queue(KText method, KText address, KText request, KText token, KTextResult answer, size_t at) {
    if (!k_mock.net) k_fail("permission_denied_connect", 0);
    if (k_mock.nreplies == 128) k_fail("resource_limit", at);
    KMockReply *r = &k_mock.replies[k_mock.nreplies++];
    r->method = k_mock_copy(method, at);
    r->address = k_mock_copy(address, at);
    r->request = k_mock_copy(request, at);
    r->token = k_mock_copy(token, at);
    r->ok = answer.ok;
    r->response = k_mock_copy(answer.ok ? answer.value : answer.error, at);
    r->at = at;
}
static void k_mock_reply(KText method, KText address, KText request, KTextResult answer, size_t at) {
    k_mock_queue(method, address, request, K_TEXT(""), answer, at);
}
static void k_mock_post_reply(KText address, KText request, KText token, KTextResult answer, size_t at) {
    k_mock_queue(K_TEXT("POST"), address, request, token, answer, at);
}
static KTextResult k_mock_request(KText method, KText address, KText request, KText token, size_t at) {
    if (!k_mock.net) k_fail("permission_denied_connect", 0);
    if (k_mock.next == k_mock.nreplies) k_fail("unexpected_network_request", at);
    KMockReply *r = &k_mock.replies[k_mock.next++];
    if (!k_equal(method, r->method) || !k_equal(address, r->address) ||
        !k_equal(request, r->request) || !k_equal(token, r->token))
        k_fail("network_request_mismatch", at);
    return r->ok ? k_text_ok(k_clone(r->response)) : k_text_err(k_clone(r->response));
}
static KTextResult k_mock_http_get(KText url, size_t at) {
    return k_mock_request(K_TEXT("GET"), url, K_TEXT(""), K_TEXT(""), at);
}
static KTextResult k_mock_http_post_json(KText url, KText body, KText token, size_t at) {
    if (!k_json_valid(body)) return k_text_error("invalid JSON");
    if (token.len > 8192 || !k_cstr(token) || memchr(token.ptr,'\n',token.len) || memchr(token.ptr,'\r',token.len))
        return k_text_error("invalid bearer token");
    return k_mock_request(K_TEXT("POST"), url, body, token, at);
}
static KTextResult k_mock_http_post_json_timeout(KText url, KText body, KText token, int64_t ms, size_t at) {
    if (ms < 1 || ms > 120000) return k_text_error("HTTP timeout must be 1..120000 milliseconds");
    return k_mock_http_post_json(url, body, token, at);
}
static KTextResult k_mock_websocket_exchange(KText url, KText message, size_t at) {
    return k_mock_request(K_TEXT("WS"), url, message, K_TEXT(""), at);
}
static KTextResult k_mock_socket(KText method, KText host, int64_t port, KText message, size_t at) {
    KText p = k_from_int(port), prefix = k_concat(host, K_TEXT(":"));
    KText address = k_concat(prefix, p);
    KTextResult answer = k_mock_request(method, address, message, K_TEXT(""), at);
    k_drop(&p); k_drop(&prefix); k_drop(&address);
    return answer;
}
static KTextResult k_mock_tcp_exchange(KText host, int64_t port, KText message, size_t at) {
    return k_mock_socket(K_TEXT("TCP"), host, port, message, at);
}
static KTextResult k_mock_udp_exchange(KText host, int64_t port, KText message, size_t at) {
    return k_mock_socket(K_TEXT("UDP"), host, port, message, at);
}
