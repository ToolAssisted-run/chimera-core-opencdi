// Guest-only libc overrides for syscalls the miniBox sandbox refuses by design,
// plus miniBox's ready-made Emulator-menu windows (Export Save Data, Registers).
// SPDX-License-Identifier: MIT
#include <cerrno>
#include <cstring>
#include <pthread.h>
#include <sched.h>
#include <signal.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

#define WBX_WINDOWS_IMPLEMENTATION
#include <waterbox_windows.h>

extern "C" {

int mkdir(const char*, mode_t) { errno = EROFS; return -1; }
int rmdir(const char*) { errno = EROFS; return -1; }
int unlink(const char*) { errno = EROFS; return -1; }
int rename(const char*, const char*) { errno = EROFS; return -1; }
int chmod(const char*, mode_t) { errno = EROFS; return -1; }

int sched_getaffinity(pid_t, size_t cpusetsize, cpu_set_t* mask)
{
	if (!mask || cpusetsize < sizeof(unsigned long)) {
		errno = EINVAL;
		return -1;
	}
	memset(mask, 0, cpusetsize);
	CPU_SET(0, mask);
	return 0;
}

int sched_setaffinity(pid_t, size_t, const cpu_set_t*) { return 0; }
int pthread_setaffinity_np(pthread_t, size_t, const cpu_set_t*) { return 0; }
int pthread_getaffinity_np(pthread_t, size_t cpusetsize, cpu_set_t* mask)
{
	return sched_getaffinity(0, cpusetsize, mask);
}

int sigaction(int, const struct sigaction*, struct sigaction* old)
{
	if (old) {
		memset(old, 0, sizeof *old);
		old->sa_handler = SIG_DFL;
	}
	return 0;
}

sighandler_t signal(int, sighandler_t) { return SIG_DFL; }

int sigaltstack(const stack_t*, stack_t* old)
{
	if (old) {
		memset(old, 0, sizeof *old);
		old->ss_flags = SS_DISABLE;
	}
	return 0;
}

char* getcwd(char* buf, size_t size)
{
	if (!buf || size < 2) {
		errno = ERANGE;
		return nullptr;
	}
	buf[0] = '/';
	buf[1] = '\0';
	return buf;
}

} // extern "C"
