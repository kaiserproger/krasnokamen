/* Linux harness preload, never linked into the server. Arm once with 'A',
 * hold the next fsync of this world's unpublished WAL batch, then release
 * with 'R' (or EOF on harness failure). No substitution for the real fsync.
 * After each successful sync, send a read-only reference to that inode so
 * the harness can inspect its bytes even if the checkpoint prunes it. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

static int (*real_fsync)(int);
static int channel = -1;
static const char *journal;
static size_t journal_len;
/* The sole journal writer owns the matching fd operations. */
static _Thread_local bool armed;

__attribute__((constructor)) static void setup(void) {
    real_fsync = dlsym(RTLD_NEXT, "fsync");
    if (!real_fsync) abort();
    journal = getenv("BATTLE_WAL_JOURNAL");
    const char *fd = getenv("BATTLE_WAL_CHANNEL");
    if (journal && fd) {
        journal_len = strlen(journal);
        channel = atoi(fd);
        if (fcntl(channel, F_SETFD, FD_CLOEXEC) < 0) abort();
    }
}

static bool wal_name(const char *path) {
    /* batch-<20 digits>-<20 digits>.bin.tmp */
    return strlen(path) == 55 && !memcmp(path, "batch-", 6) && path[26] == '-' &&
        strspn(path + 6, "0123456789") == 20 &&
        strspn(path + 27, "0123456789") == 20 && !strcmp(path + 47, ".bin.tmp");
}

static bool notify(char kind, char *name, int file) {
    struct iovec iov[] = {{&kind, 1}, {name, strlen(name)}};
    struct msghdr msg = {.msg_iov = iov, .msg_iovlen = 2};
    union {
        struct cmsghdr align;
        char data[CMSG_SPACE(sizeof(int))];
    } control = {0};
    if (file >= 0) {
        msg.msg_control = control.data;
        msg.msg_controllen = sizeof(control.data);
        struct cmsghdr *cmsg = CMSG_FIRSTHDR(&msg);
        cmsg->cmsg_level = SOL_SOCKET;
        cmsg->cmsg_type = SCM_RIGHTS;
        cmsg->cmsg_len = CMSG_LEN(sizeof(int));
        memcpy(CMSG_DATA(cmsg), &file, sizeof(file));
    }
    return sendmsg(channel, &msg, MSG_NOSIGNAL | MSG_DONTWAIT) > 0;
}

int fsync(int fd) {
    const int caller_errno = errno;
    char procfd[64], path[PATH_MAX];
    char *name = NULL;
    if (channel >= 0) {
        snprintf(procfd, sizeof(procfd), "/proc/self/fd/%d", fd);
        ssize_t len = readlink(procfd, path, sizeof(path) - 1);
        if (len > 0 && (size_t)len > journal_len) {
            path[len] = '\0';
            if (!memcmp(path, journal, journal_len) && path[journal_len] == '/' &&
                    wal_name(path + journal_len + 1)) {
                name = path + journal_len + 1;
            }
        }
    }
    if (name && !armed) {
        char command;
        if (recv(channel, &command, 1, MSG_DONTWAIT) == 1 && command == 'A') {
            armed = true;
            if (notify('H', name, -1)) {
                ssize_t n;
                do { n = recv(channel, &command, 1, 0); } while (n < 0 && errno == EINTR);
                /* EOF releases on harness failure; no syscall is skipped. */
            }
        }
    }
    errno = caller_errno;
    const int result = real_fsync(fd);
    const int sync_errno = errno;
    if (name && armed && result == 0) {
        int file = open(procfd, O_RDONLY | O_CLOEXEC);
        if (file >= 0) {
            notify('S', name, file);
            close(file);
        }
    }
    errno = sync_errno;
    return result;
}
