// Linux/glibc test process only. The thread writing Rune's frame markers also builds the UI.
// Count requests, not live blocks. Write directly to the harness log without allocating.
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);
static _Thread_local uint64_t counts[2];

static void *record(void *ptr, size_t n) {
    if (ptr) {
        counts[0]++;
        counts[1] += n;
    }
    return ptr;
}
void *malloc(size_t n) { return record(__libc_malloc(n), n); }
void *calloc(size_t n, size_t size) { return record(__libc_calloc(n, size), n * size); }
void *realloc(void *ptr, size_t n) { return record(__libc_realloc(ptr, n), n); }

ssize_t write(int fd, const void *buf, size_t len) {
    if (fd == 1 && len >= 6 && memcmp(buf, "frame ", 6) == 0) {
        char line[] = "allocs: 0000000000000000 0000000000000000\n";
        for (int i = 0; i < 2; i++)
            for (int j = 0; j < 16; j++)
                line[23 + 17*i - j] = "0123456789abcdef"[(counts[i] >> (4*j)) & 15];
        syscall(SYS_write, 2, line, sizeof(line) - 1);
        counts[0] = counts[1] = 0;
    }
    return syscall(SYS_write, fd, buf, len);
}
