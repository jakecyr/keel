/* Host generated property batches are bounded and validated against each
   declaration before they are sent to this isolated worker. */
K_GLOBAL uint64_t k_reached;
K_GLOBAL FILE *k_inputs;
static int64_t k_next_input(void) {
    int64_t n;
    if (!k_inputs || fread(&n, sizeof(n), 1, k_inputs) != 1) k_fail("invalid_batch", 0);
    return n;
}
static KList k_list_input(int64_t limit) {
    int64_t len = k_next_input();
    if (len < 0 || len > limit) k_fail("invalid_batch", 0);
    KList list = k_list_new();
    for (int64_t i=0; i<len; ++i) k_list_push(&list, k_next_input());
    return list;
}
static void k_input_batch(const char *path, size_t count, void (*run)(void)) {
    k_inputs = fopen(path, "rb");
    if (!k_inputs) k_fail("invalid_batch", 0);
    k_has_value = true;
    for (size_t i=0; i<count; ++i) {
        k_case_value = (int64_t)i;
        run();
    }
    k_has_value = false;
    if (fgetc(k_inputs) != EOF || ferror(k_inputs)) k_fail("invalid_batch", 0);
    fclose(k_inputs);
    fprintf(stderr, "{\"reached\":%" PRIu64 "}\n", k_reached);
}
