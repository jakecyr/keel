/* A scope owns the runnable queue, worker handles, results and cancellation.
   Only immutable scalar inputs cross thread boundaries. */
typedef KField (*KStep)(int64_t, int64_t);
typedef struct {
    KStep step;
    int64_t id, state;
    KField action;
} KTask;
static void *k_resume_task(void *arg) {
    KTask *task = arg;
    bool outer = k_in_parallel;
    k_in_parallel = true;
    task->action = task->step(task->id, task->state);
    k_in_parallel = outer;
    return NULL;
}
static KResult k_task_scope(KList input, KStep step, int64_t width, int64_t fuel,
                            int64_t seed, KList *output, bool simulate) {
    if (width < 1 || width > 4 || fuel < 0 || fuel > 100000 || input.len > 4096)
        return k_err(K_TEXT("invalid task limits"));
    KList states = k_list_clone(input);
    KList ready = k_list_new();
    uint64_t random = seed ? (uint64_t)seed : 1;
    for (size_t i=0; i<input.len; ++i) k_list_push(&ready, (int64_t)i);
    for (size_t i=ready.len; i>1; --i) {
        size_t j = k_random(&random) % i;
        int64_t tmp = ready.ptr[i-1];
        ready.ptr[i-1] = ready.ptr[j];
        ready.ptr[j] = tmp;
    }
    size_t pending = ready.len, head = 0;
    int64_t steps = 0;
    KResult result = k_ok(0);
    while (pending) {
        if (steps == fuel) {
            result = k_err(K_TEXT("task step budget exhausted"));
            break;
        }
        size_t count = pending < (size_t)width ? pending : (size_t)width;
        if ((int64_t)count > fuel-steps) count = (size_t)(fuel-steps);
        KTask wave[4] = {0};
        pthread_t workers[4];
        size_t started = 0;
        for (size_t i=0; i<count; ++i) {
            int64_t id = ready.ptr[head];
            head = (head+1) % ready.len;
            pending--;
            wave[i] = (KTask){step, id, states.ptr[id], {0}};
            if (simulate || k_in_parallel || count == 1) {
                k_resume_task(&wave[i]);
            } else {
                if (pthread_create(&workers[started], NULL, k_resume_task, &wave[i])) {
                    for (size_t j=0; j<started; ++j) pthread_join(workers[j],NULL);
                    for (size_t j=0; j<started; ++j) k_drop(&wave[j].action);
                    k_drop(&states);
                    k_drop(&ready);
                    k_fail("thread_start_failed", 0);
                }
                started++;
            }
        }
        for (size_t i=0; i<started; ++i)
            if (pthread_join(workers[i],NULL)) k_fail("thread_join_failed",0);
        steps += (int64_t)count;
        /* A wave commits in dispatch order, regardless of completion order. */
        for (size_t i=0; i<count; ++i) {
            KData *action = wave[i].action.as.data;
            int64_t id = wave[i].id;
            if (result.ok && action->tag == 2) {
                result = k_err(k_move(&action->fields[0].as.text));
            } else if (result.ok) {
                states.ptr[id] = action->fields[0].as.integer;
                if (action->tag == 0) {
                    ready.ptr[(head+pending) % ready.len] = id;
                    pending++;
                }
            }
            k_drop(&wave[i].action);
        }
        if (!result.ok) break;
    }
    k_drop(&ready);
    if (result.ok) {
        k_drop(output);
        *output = k_move(&states);
        result.value = steps;
    }
    k_drop(&states);
    return result;
}

static KResult k_task_publish(KList input, KStep step, int64_t width, int64_t fuel,
                              int64_t seed, KChannel *out, bool simulate) {
    if (out->closed || input.len > out->storage.len - out->len)
        return k_err(K_TEXT("channel unavailable"));
    KList batch = {0};
    KResult result = k_task_scope(input,step,width,fuel,seed,&batch,simulate);
    if (result.ok) {
        for (size_t i=0;i<batch.len;i++) k_channel_send(out,batch.ptr[i]);
    }
    k_list_drop(&batch);
    return result;
}
