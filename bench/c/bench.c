/* hiredis: decodes a file of replies, or encodes commands, and prints how long one pass takes.
 * Usage: bench decode|scan FILE MIN_MS, or bench encode - MIN_MS. See ../README.md. */
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#include "hiredis.h"
#include "sds.h"
#ifdef USE_MIMALLOC
#include "mimalloc.h"
#endif

#define CHUNK (16 * 1024)
#define COMMANDS 10000
#define MAX_PASSES 100000

typedef struct { uint64_t replies, leaves, bytes, sum; } Check;

static uint64_t now_ns(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

static void die(const char *what) {
    fprintf(stderr, "%s\n", what);
    exit(1);
}

static void visit(const redisReply *r, Check *c) {
    switch (r->type) {
    case REDIS_REPLY_ARRAY: case REDIS_REPLY_MAP: case REDIS_REPLY_SET:
        for (size_t i = 0; i < r->elements; i++) visit(r->element[i], c);
        return;
    case REDIS_REPLY_STRING: case REDIS_REPLY_STATUS: c->bytes += r->len; break;
    case REDIS_REPLY_INTEGER: case REDIS_REPLY_BOOL: c->sum += (uint64_t)r->integer; break;
    case REDIS_REPLY_DOUBLE: c->sum += (uint64_t)llround(r->dval * 10000); break;
    default: break;
    }
    c->leaves++;
}

/* One pass over the stream, in the 16 KiB pieces that redisBufferRead reads. */
static uint64_t decode(redisReader *reader, const char *src, size_t len, int build, Check *check) {
    uint64_t replies = 0;
    for (size_t at = 0; at < len; at += CHUNK) {
        size_t n = len - at < CHUNK ? len - at : CHUNK;
        if (redisReaderFeed(reader, src + at, n) != REDIS_OK) die(reader->errstr);
        for (;;) {
            void *reply = NULL;
            if (redisReaderGetReply(reader, &reply) != REDIS_OK) die(reader->errstr);
            if (reply == NULL) break;
            replies++;
            if (build) {
                if (check) visit(reply, check);
                freeReplyObject(reply);
            }
        }
    }
    return replies;
}

/* What redisAppendCommandArgv does for each command, on a buffer of our own. */
static void encode(sds *out, char (*keys)[32], char (*values)[33]) {
    sdsclear(*out);
    for (int i = 0; i < COMMANDS; i++) {
        const char *argv[] = {"SET", keys[i], values[i], "EX", "60"};
        const size_t lens[] = {3, 16, 32, 2, 2};
        sds cmd;
        long long n = redisFormatSdsCommandArgv(&cmd, 5, argv, lens);
        if (n < 0) die("format");
        *out = sdscatlen(*out, cmd, (size_t)n);
        sdsfree(cmd);
    }
}

static int by_value(const void *a, const void *b) {
    uint64_t x = *(const uint64_t *)a, y = *(const uint64_t *)b;
    return (x > y) - (x < y);
}

int main(int argc, char **argv) {
    if (argc != 4) die("usage: bench decode|scan|encode FILE MIN_MS");
#ifdef USE_MIMALLOC
    hiredisAllocFuncs mi = {mi_malloc, mi_calloc, mi_realloc, mi_strdup, mi_free};
    hiredisSetAllocators(&mi);
#endif
    int encoding = strcmp(argv[1], "encode") == 0, building = strcmp(argv[1], "decode") == 0;
    uint64_t min_ns = strtoull(argv[3], NULL, 10) * 1000000u;
    char *src = NULL;
    size_t len = 0;
    static char keys[COMMANDS][32], values[COMMANDS][33];
    sds out = sdsempty();
    redisReader *reader = building ? redisReaderCreate() : redisReaderCreateWithFunctions(NULL);
    Check check = {0};
    char result[128];

    if (encoding) {
        for (int i = 0; i < COMMANDS; i++) {
            snprintf(keys[i], sizeof keys[i], "key:%012d", i);
            snprintf(values[i], sizeof values[i], "%032d", i * 7);
        }
        encode(&out, keys, values);
        uint64_t hash = 14695981039346656037u;
        for (size_t i = 0; i < sdslen(out); i++) hash = (hash ^ (uint8_t)out[i]) * 1099511628211u;
        check.replies = COMMANDS;
        len = sdslen(out);
        snprintf(result, sizeof result, "%zu:%llu", len, (unsigned long long)hash);
    } else {
        FILE *f = fopen(argv[2], "rb");
        if (!f) die("open");
        fseek(f, 0, SEEK_END);
        len = (size_t)ftell(f);
        rewind(f);
        src = malloc(len);
        if (!src || fread(src, 1, len, f) != len) die("read");
        fclose(f);
        check.replies = decode(reader, src, len, building, &check);
        if (building)
            snprintf(result, sizeof result, "%llu:%llu:%llu:%llu", (unsigned long long)check.replies,
                (unsigned long long)check.leaves, (unsigned long long)check.bytes, (unsigned long long)check.sum);
        else
            snprintf(result, sizeof result, "%llu", (unsigned long long)check.replies);
    }

    static uint64_t times[MAX_PASSES];
    size_t passes = 0;
    volatile uint64_t sink = 0;
    /* The first fifth of the time warms up and isn't counted. */
    uint64_t begin = now_ns(), warm = begin + min_ns / 5, stop = warm + min_ns;
    for (uint64_t t0 = begin; t0 < stop && passes < MAX_PASSES;) {
        if (encoding) { encode(&out, keys, values); sink += sdslen(out); }
        else sink += decode(reader, src, len, building, NULL);
        uint64_t t1 = now_ns();
        if (t0 >= warm || passes == 0) times[t0 >= warm ? passes++ : 0] = t1 - t0;
        t0 = t1;
    }
    if (passes == 0) passes = 1;
    qsort(times, passes, sizeof times[0], by_value);
    printf("{\"median_ns\":%llu,\"min_ns\":%llu,\"passes\":%zu,\"replies\":%llu,\"bytes\":%zu,\"check\":\"%s\"}\n",
        (unsigned long long)times[passes / 2], (unsigned long long)times[0], passes,
        (unsigned long long)check.replies, len, result);
    return 0;
}
