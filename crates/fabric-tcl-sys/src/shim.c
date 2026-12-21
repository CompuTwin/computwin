#include <tcl.h>
#include <stdatomic.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>

extern void *computwin_tclp_alloc_orig(size_t reqSize);
extern void *computwin_tclp_realloc_orig(void *ptr, size_t reqSize);
extern void computwin_tclp_free_orig(void *ptr);

/* Tcl's cache statistics charge frees to the calling thread, which need
   not be the one that allocated the block. Keep an account per evaluation.
   The evaluation and each live block hold a reference, so a block may
   outlive its interpreter or be freed on a different thread. */
typedef struct {
    atomic_size_t refs;
    atomic_size_t live;
} MemoryAccount;

typedef struct {
    _Alignas(max_align_t) MemoryAccount *owner;
    size_t size;
} Charge;

static _Thread_local MemoryAccount *g_account = NULL;

static void release_account(MemoryAccount *account) {
    if (account && atomic_fetch_sub(&account->refs, 1) == 1) free(account);
}

static void uncharge(Charge charge) {
    if (!charge.owner) return;
    atomic_fetch_sub(&charge.owner->live, charge.size);
    release_account(charge.owner);
}

static _Thread_local size_t g_mem_limit = 0;
static _Thread_local size_t g_obj_live = 0;
static _Thread_local size_t g_mem_peak = 0;
static _Thread_local int g_mem_exceeded = 0;
static _Thread_local Tcl_AsyncHandler g_mem_async = NULL;
static _Thread_local int g_mem_cancel_marked = 0;

static size_t computwin_live_bytes(void) {
    size_t alloc = g_account ? atomic_load(&g_account->live) : 0;
    return alloc > SIZE_MAX - g_obj_live ? SIZE_MAX : alloc + g_obj_live;
}

static void computwin_check_memory(Tcl_Interp *interp) {
    size_t live = computwin_live_bytes();
    if (live > g_mem_peak) g_mem_peak = live;
    if (g_mem_limit && live > g_mem_limit) {
        g_mem_exceeded = 1;
        /* Tcl_Alloc panics on NULL. Let the completed allocator operation return,
           then deliver a cancellation at Tcl's next interpreter-safe boundary. */
    }
    if (g_mem_exceeded && g_mem_async && !g_mem_cancel_marked) {
        g_mem_cancel_marked = 1;
        Tcl_AsyncMark(g_mem_async);
    }
    (void)interp;
}

static int computwin_check_projected_memory(size_t live, size_t subtract, size_t add) {
    size_t base = live >= subtract ? live - subtract : 0;
    size_t projected = base > SIZE_MAX - add ? SIZE_MAX : base + add;
    if (projected > g_mem_peak) g_mem_peak = projected;
    if (!g_mem_limit || projected <= g_mem_limit) return 0;
    g_mem_exceeded = 1;
    if (g_mem_async && !g_mem_cancel_marked) {
        g_mem_cancel_marked = 1;
        Tcl_AsyncMark(g_mem_async);
    }
    return 1;
}

/* Tcl_AttemptAlloc/Realloc callers can recover from NULL, unlike Tcl_Alloc. */
int computwin_tcl_attempt_alloc_exceeded(size_t reqSize) {
    if (reqSize <= 1024 * 1024) return 0;
    return computwin_check_projected_memory(computwin_live_bytes(), 0, reqSize);
}

int computwin_tcl_attempt_realloc_exceeded(void *ptr, size_t reqSize) {
    if (reqSize <= 1024 * 1024) return 0;
    Charge *old = ptr ? (Charge *)ptr - 1 : NULL;
    size_t oldSize = old && old->owner == g_account ? old->size : 0;
    return computwin_check_projected_memory(computwin_live_bytes(), oldSize, reqSize);
}

int computwin_tcl_preflight_allocation(size_t reqSize) {
    return computwin_check_projected_memory(computwin_live_bytes(), 0, reqSize);
}

static int computwin_memory_async(void *clientData, Tcl_Interp *interp, int code) {
    (void)clientData;
    if (!g_mem_exceeded || !interp) return code;
    Tcl_SetObjResult(interp, Tcl_NewStringObj("constraint evaluation memory budget exceeded", -1));
    Tcl_SetErrorCode(interp, "COMPUTWIN", "RESOURCE", "MEMORY", (char *)NULL);
    /* This runs at Tcl's async safe point, so unwind through catch/eval frames. */
    Tcl_CancelEval(interp, NULL, NULL, TCL_CANCEL_UNWIND);
    return TCL_ERROR;
}

void computwin_tcl_obj_alloc(void *ptr, size_t size) {
    (void)ptr;
    g_obj_live = g_obj_live > SIZE_MAX - size ? SIZE_MAX : g_obj_live + size;
    computwin_check_memory(NULL);
}

void computwin_tcl_obj_free(void *ptr, size_t size) {
    (void)ptr;
    g_obj_live = g_obj_live < size ? 0 : g_obj_live - size;
}

static void *charge_block(Charge *block, size_t size) {
    if (!block) return NULL;
    block->owner = g_account;
    block->size = size;
    if (g_account) {
        atomic_fetch_add(&g_account->refs, 1);
        atomic_fetch_add(&g_account->live, size);
        computwin_check_memory(NULL);
    }
    return block + 1;
}

void *TclpAlloc(size_t reqSize) {
    if (reqSize > PTRDIFF_MAX - sizeof(Charge)) return NULL;
    return charge_block(computwin_tclp_alloc_orig(sizeof(Charge) + reqSize), reqSize);
}

void *TclpRealloc(void *ptr, size_t reqSize) {
    if (!ptr) return TclpAlloc(reqSize);
    if (reqSize > PTRDIFF_MAX - sizeof(Charge)) return NULL;
    Charge *block = (Charge *)ptr - 1;
    Charge prior = *block;
    void *result = computwin_tclp_realloc_orig(block, sizeof(Charge) + reqSize);
    if (!result) return NULL; /* A failed realloc leaves the old charge intact. */
    uncharge(prior);
    return charge_block(result, reqSize);
}

void TclpFree(void *ptr) {
    if (!ptr) return;
    Charge *block = (Charge *)ptr - 1;
    uncharge(*block);
    computwin_tclp_free_orig(block);
}

typedef int (*computwin_puts_cb)(
    void *ctx,
    int is_stderr,
    const char *data,
    size_t len,
    int newline,
    char **err_out,
    size_t *err_len_out
);

typedef int (*computwin_gets_cb)(
    void *ctx,
    char **out_data,
    size_t *out_len
);

typedef struct {
    void *ctx;
    computwin_puts_cb on_puts;
    computwin_gets_cb on_gets;
    int exited;
    int exit_code;
} ShimState;

static int shim_puts_cmd(void *clientData, Tcl_Interp *interp, int objc, Tcl_Obj *const objv[]) {
    ShimState *state = (ShimState *)clientData;
    int newline = 1;
    int argi = 1;
    if (argi < objc) {
        const char *first = Tcl_GetString(objv[argi]);
        if (strcmp(first, "-nonewline") == 0) {
            newline = 0;
            argi++;
        }
    }
    int rem = objc - argi;
    if (rem == 1) {
        Tcl_Size len = 0;
        const char *str = Tcl_GetStringFromObj(objv[argi], &len);
        char *err = NULL;
        size_t err_len = 0;
        int rc = state->on_puts(state->ctx, 0, str, (size_t)len, newline, &err, &err_len);
        if (rc != 0) {
            if (err != NULL) {
                Tcl_SetObjResult(interp, Tcl_NewStringObj(err, (Tcl_Size)err_len));
                free(err);
            }
            if (rc == 2) {
                Tcl_CancelEval(interp, NULL, NULL, TCL_CANCEL_UNWIND);
            }
            return TCL_ERROR;
        }
        return TCL_OK;
    } else if (rem == 2) {
        const char *chan = Tcl_GetString(objv[argi]);
        if (strcmp(chan, "stdout") == 0 || strcmp(chan, "stderr") == 0) {
            int is_stderr = (strcmp(chan, "stderr") == 0) ? 1 : 0;
            Tcl_Size len = 0;
            const char *str = Tcl_GetStringFromObj(objv[argi + 1], &len);
            char *err = NULL;
            size_t err_len = 0;
            int rc = state->on_puts(state->ctx, is_stderr, str, (size_t)len, newline, &err, &err_len);
            if (rc != 0) {
                if (err != NULL) {
                    Tcl_SetObjResult(interp, Tcl_NewStringObj(err, (Tcl_Size)err_len));
                    free(err);
                }
                return TCL_ERROR;
            }
            return TCL_OK;
        }
    }
    /* Delegate non-stdout/stderr calls to ::__computwin_orig_puts */
    Tcl_Obj **fwd = (Tcl_Obj **)malloc(sizeof(Tcl_Obj *) * (size_t)objc);
    if (!fwd) {
        Tcl_SetResult(interp, "out of memory", TCL_STATIC);
        return TCL_ERROR;
    }
    fwd[0] = Tcl_NewStringObj("::__computwin_orig_puts", -1);
    Tcl_IncrRefCount(fwd[0]);
    for (int i = 1; i < objc; i++) {
        fwd[i] = objv[i];
    }
    int code = Tcl_EvalObjv(interp, objc, fwd, 0);
    Tcl_DecrRefCount(fwd[0]);
    free(fwd);
    return code;
}

static int shim_flush_cmd(void *clientData, Tcl_Interp *interp, int objc, Tcl_Obj *const objv[]) {
    (void)clientData;
    if (objc == 2) {
        const char *chan = Tcl_GetString(objv[1]);
        if (strcmp(chan, "stdout") == 0 || strcmp(chan, "stderr") == 0) {
            return TCL_OK;
        }
    }
    Tcl_Obj **fwd = (Tcl_Obj **)malloc(sizeof(Tcl_Obj *) * (size_t)objc);
    if (!fwd) {
        Tcl_SetResult(interp, "out of memory", TCL_STATIC);
        return TCL_ERROR;
    }
    fwd[0] = Tcl_NewStringObj("::__computwin_orig_flush", -1);
    Tcl_IncrRefCount(fwd[0]);
    for (int i = 1; i < objc; i++) {
        fwd[i] = objv[i];
    }
    int code = Tcl_EvalObjv(interp, objc, fwd, 0);
    Tcl_DecrRefCount(fwd[0]);
    free(fwd);
    return code;
}

static int shim_gets_cmd(void *clientData, Tcl_Interp *interp, int objc, Tcl_Obj *const objv[]) {
    ShimState *state = (ShimState *)clientData;
    if (objc >= 2) {
        const char *chan = Tcl_GetString(objv[1]);
        if (strcmp(chan, "stdin") == 0) {
            char *data = NULL;
            size_t len = 0;
            int has_line = state->on_gets(state->ctx, &data, &len);
            if (objc == 3) {
                const char *var_name = Tcl_GetString(objv[2]);
                if (!has_line) {
                    Tcl_SetVar2Ex(interp, var_name, NULL, Tcl_NewStringObj("", 0), 0);
                    Tcl_SetObjResult(interp, Tcl_NewWideIntObj(-1));
                    return TCL_OK;
                }
                Tcl_Obj *val = Tcl_NewStringObj(data ? data : "", (Tcl_Size)len);
                if (data) free(data);
                if (Tcl_SetVar2Ex(interp, var_name, NULL, val, TCL_LEAVE_ERR_MSG) == NULL) {
                    return TCL_ERROR;
                }
                Tcl_SetObjResult(interp, Tcl_NewWideIntObj((Tcl_WideInt)len));
                return TCL_OK;
            } else if (objc == 2) {
                if (!has_line) {
                    Tcl_SetObjResult(interp, Tcl_NewStringObj("", 0));
                    return TCL_OK;
                }
                Tcl_Obj *val = Tcl_NewStringObj(data ? data : "", (Tcl_Size)len);
                if (data) free(data);
                Tcl_SetObjResult(interp, val);
                return TCL_OK;
            }
        }
    }
    Tcl_Obj **fwd = (Tcl_Obj **)malloc(sizeof(Tcl_Obj *) * (size_t)objc);
    if (!fwd) {
        Tcl_SetResult(interp, "out of memory", TCL_STATIC);
        return TCL_ERROR;
    }
    fwd[0] = Tcl_NewStringObj("::__computwin_orig_gets", -1);
    Tcl_IncrRefCount(fwd[0]);
    for (int i = 1; i < objc; i++) {
        fwd[i] = objv[i];
    }
    int code = Tcl_EvalObjv(interp, objc, fwd, 0);
    Tcl_DecrRefCount(fwd[0]);
    free(fwd);
    return code;
}

static int shim_exit_cmd(void *clientData, Tcl_Interp *interp, int objc, Tcl_Obj *const objv[]) {
    ShimState *state = (ShimState *)clientData;
    int code = 0;
    if (objc >= 2) {
        Tcl_GetIntFromObj(interp, objv[1], &code);
    }
    state->exited = 1;
    state->exit_code = code;
    Tcl_CancelEval(interp, NULL, NULL, TCL_CANCEL_UNWIND);
    return TCL_ERROR;
}

static int shim_clock_cmd(void *clientData, Tcl_Interp *interp, int objc, Tcl_Obj *const objv[]) {
    (void)clientData;
    if (objc < 2) {
        Tcl_SetResult(interp, "wrong # args: should be \"clock option ?arg ...?\"", TCL_STATIC);
        return TCL_ERROR;
    }
    const char *sub = Tcl_GetString(objv[1]);
    Tcl_Time now;
    Tcl_GetTime(&now);
    if (strcmp(sub, "milliseconds") == 0) {
        Tcl_WideInt ms = (Tcl_WideInt)now.sec * 1000 + (Tcl_WideInt)(now.usec / 1000);
        Tcl_SetObjResult(interp, Tcl_NewWideIntObj(ms));
        return TCL_OK;
    }
    if (strcmp(sub, "microseconds") == 0) {
        Tcl_WideInt us = (Tcl_WideInt)now.sec * 1000000 + (Tcl_WideInt)now.usec;
        Tcl_SetObjResult(interp, Tcl_NewWideIntObj(us));
        return TCL_OK;
    }
    if (strcmp(sub, "seconds") == 0) {
        Tcl_SetObjResult(interp, Tcl_NewWideIntObj((Tcl_WideInt)now.sec));
        return TCL_OK;
    }
    Tcl_SetResult(interp, "unsupported clock subcommand in embedded Tcl", TCL_STATIC);
    return TCL_ERROR;
}

void computwin_tcl_init_once(void) {
    Tcl_FindExecutable(NULL);
}

void computwin_tcl_cancel(void *interp_ptr) {
    if (interp_ptr) {
        Tcl_CancelEval((Tcl_Interp *)interp_ptr, NULL, NULL, TCL_CANCEL_UNWIND);
    }
}

typedef void (*computwin_interp_cb)(void *ctx, void *interp_ptr);

static void finish_evaluation(Tcl_Interp *interp, int *mem_exceeded_out, size_t *mem_peak_out) {
    *mem_exceeded_out = g_mem_exceeded;
    *mem_peak_out = g_mem_peak;
    if (g_mem_async) Tcl_AsyncDelete(g_mem_async);
    g_mem_async = NULL;
    g_mem_cancel_marked = 0;
    g_mem_limit = 0;
    release_account(g_account);
    g_account = NULL;
    if (interp) Tcl_DeleteInterp(interp);
}

int computwin_tcl_eval(
    const char *script,
    size_t script_len,
    uint64_t wall_time_ms,
    size_t max_memory_bytes,
    void *ctx,
    computwin_interp_cb on_interp,
    computwin_puts_cb on_puts,
    computwin_gets_cb on_gets,
    char **error_info_out,
    size_t *error_info_len_out,
    int *timed_out_out,
    int *mem_exceeded_out,
    size_t *mem_peak_out
) {
    *error_info_out = NULL;
    *error_info_len_out = 0;
    *timed_out_out = 0;
    *mem_exceeded_out = 0;
    *mem_peak_out = 0;

    g_account = malloc(sizeof(*g_account));
    if (!g_account) return 1;
    atomic_init(&g_account->refs, 1);
    atomic_init(&g_account->live, 0);
    g_mem_limit = max_memory_bytes;
    g_mem_peak = 0;
    g_mem_exceeded = 0;
    g_obj_live = 0;
    g_mem_async = NULL;
    g_mem_cancel_marked = 0;

    Tcl_Interp *interp = Tcl_CreateInterp();
    if (!interp) {
        finish_evaluation(interp, mem_exceeded_out, mem_peak_out);
        return 1;
    }
    g_mem_async = Tcl_AsyncCreate(computwin_memory_async, NULL);
    computwin_check_memory(interp);

    if (wall_time_ms > 0) {
        Tcl_Time limit;
        Tcl_GetTime(&limit);
        limit.sec += (long long)(wall_time_ms / 1000);
        limit.usec += (long)((wall_time_ms % 1000) * 1000);
        if (limit.usec >= 1000000) {
            limit.sec += 1;
            limit.usec -= 1000000;
        }
        Tcl_LimitSetTime(interp, &limit);
        Tcl_LimitSetGranularity(interp, TCL_LIMIT_TIME, 1);
        Tcl_LimitTypeSet(interp, TCL_LIMIT_TIME);
    }

    ShimState state;
    state.ctx = ctx;
    state.on_puts = on_puts;
    state.on_gets = on_gets;
    state.exited = 0;
    state.exit_code = 0;

    const char *rename_script =
        "rename ::puts ::__computwin_orig_puts\n"
        "rename ::flush ::__computwin_orig_flush\n"
        "rename ::gets ::__computwin_orig_gets\n";
    if (Tcl_EvalEx(interp, rename_script, -1, 0) != TCL_OK) {
        finish_evaluation(interp, mem_exceeded_out, mem_peak_out);
        return 1;
    }

    Tcl_CreateObjCommand(interp, "::puts", shim_puts_cmd, &state, NULL);
    Tcl_CreateObjCommand(interp, "::flush", shim_flush_cmd, &state, NULL);
    Tcl_CreateObjCommand(interp, "::gets", shim_gets_cmd, &state, NULL);
    Tcl_CreateObjCommand(interp, "::clock", shim_clock_cmd, NULL, NULL);
    Tcl_CreateObjCommand(interp, "::exit", shim_exit_cmd, &state, NULL);

    if (on_interp) {
        on_interp(ctx, (void *)interp);
    }

    int code = Tcl_EvalEx(interp, script, (Tcl_Size)script_len, 0);
    if (on_interp) {
        on_interp(ctx, NULL);
    }
    if (state.exited) {
        finish_evaluation(interp, mem_exceeded_out, mem_peak_out);
        return state.exit_code;
    }
    if (Tcl_LimitTypeExceeded(interp, TCL_LIMIT_TIME) || Tcl_Canceled(interp, 0) == TCL_ERROR) {
        *timed_out_out = 1;
    }

    int exit_code = 0;
    if (code != TCL_OK) {
        exit_code = 1;
        const char *err = Tcl_GetVar2(interp, "errorInfo", NULL, TCL_GLOBAL_ONLY);
        if (!err || err[0] == '\0') {
            err = Tcl_GetStringResult(interp);
        }
        if (err) {
            size_t len = strlen(err);
            char *copy = (char *)malloc(len + 1);
            if (copy) {
                memcpy(copy, err, len + 1);
                *error_info_out = copy;
                *error_info_len_out = len;
            }
        }
    }

    finish_evaluation(interp, mem_exceeded_out, mem_peak_out);
    return exit_code;
}

void computwin_tcl_free(char *ptr) {
    if (ptr) {
        free(ptr);
    }
}
