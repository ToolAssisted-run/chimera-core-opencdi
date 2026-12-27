/* Host driver for OpenCDi's core.wbx: mounts every regular file in <work-dir>,
 * runs the same frame loop as run-native, and optionally tests --rerecord,
 * --save-state / --load-state (cross-process session test), --turbo-every,
 * --stall-ms, --dump-domain, and --export-save. */
#include "minibox.h"

#include <dirent.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>

typedef struct { const uint8_t *p; size_t len, pos; } reader;
static intptr_t buf_read(uintptr_t ud, uint8_t *d, uintptr_t n)
{
	reader *r = (reader *)ud;
	size_t avail = r->len - r->pos;
	if (n > avail) n = avail;
	memcpy(d, r->p + r->pos, n);
	r->pos += n;
	return (intptr_t)n;
}

typedef struct { uint8_t *b; size_t len, cap, pos; } membuf;
static int32_t mem_write(uintptr_t ud, const uint8_t *d, uintptr_t n)
{
	membuf *m = (membuf *)ud;
	if (m->len + n > m->cap) {
		m->cap = (m->len + n) * 2 + 64;
		m->b = (uint8_t *)realloc(m->b, m->cap);
	}
	memcpy(m->b + m->len, d, n);
	m->len += n;
	return 0;
}
static intptr_t mem_read(uintptr_t ud, uint8_t *d, uintptr_t n)
{
	membuf *m = (membuf *)ud;
	uintptr_t avail = m->len - m->pos;
	if (n > avail) n = avail;
	memcpy(d, m->b + m->pos, n);
	m->pos += n;
	return (intptr_t)n;
}

static uint8_t *slurp(const char *path, size_t *out_len)
{
	FILE *f = fopen(path, "rb");
	if (!f) { perror(path); exit(1); }
	fseek(f, 0, SEEK_END);
	long n = ftell(f);
	fseek(f, 0, SEEK_SET);
	uint8_t *b = (uint8_t *)malloc(n > 0 ? (size_t)n : 1);
	if (n > 0 && fread(b, 1, (size_t)n, f) != (size_t)n) { perror(path); exit(1); }
	fclose(f);
	*out_len = n > 0 ? (size_t)n : 0;
	return b;
}

static uint64_t fnv1a(const uint8_t *p, size_t n)
{
	uint64_t h = 0xcbf29ce484222325ULL;
	for (size_t i = 0; i < n; i++) {
		h ^= p[i];
		h *= 0x100000001b3ULL;
	}
	return h;
}

static void fail_mb(const char *what, mb_return *r)
{
	if (r->error_message[0]) {
		fprintf(stderr, "%s: %s\n", what, (const char *)r->error_message);
		exit(1);
	}
}

typedef int32_t (MB_GUEST_ABI *i32fn)(void);
typedef int32_t (MB_GUEST_ABI *i32fn_i32)(int32_t);
typedef int64_t (MB_GUEST_ABI *i64fn_i32)(int32_t);
typedef uint64_t (MB_GUEST_ABI *u64fn)(void);
typedef uintptr_t (MB_GUEST_ABI *ptrfn)(void);
typedef uintptr_t (MB_GUEST_ABI *ptrfn_i32)(int32_t);
typedef void (MB_GUEST_ABI *framefn)(uint64_t);
typedef void (MB_GUEST_ABI *voidfn_i32)(int32_t);
typedef void (MB_GUEST_ABI *setfn)(int32_t, int32_t);

static uintptr_t proc(mb_host *h, const char *name)
{
	mb_return r;
	wbx_get_proc_addr(h, name, &r);
	fail_mb(name, &r);
	if (!r.data) { fprintf(stderr, "core.wbx exports no %s\n", name); exit(2); }
	return r.data;
}

typedef struct { uint64_t start, len; uint32_t wire; } Press;
typedef struct { uint64_t frame; int idx, val; } AxisEv;
typedef struct { const char *name; const char *out; } DumpReq;

int main(int argc, char **argv)
{
	if (argc < 3) {
		fprintf(stderr, "usage: run-wbx <core.wbx> <work-dir> [options]\n");
		return 2;
	}
	const char *wbx_path = argv[1];
	const char *work_dir = argv[2];
	uint64_t frames = 60;
	int rerecord = 0;
	int turbo_every = 0;
	uint64_t stall_ms = 0;
	const char *save_state_path = NULL;
	uint64_t save_state_at = 0;
	const char *load_state_path = NULL;
	const char *export_save = NULL;
	Press presses[64]; int npress = 0;
	AxisEv axes[64]; int naxes = 0;
	DumpReq dumps[16]; int ndumps = 0;

	for (int i = 3; i < argc; i++) {
		if (!strcmp(argv[i], "--frames") && i + 1 < argc) {
			frames = strtoull(argv[++i], NULL, 10);
		} else if (!strcmp(argv[i], "--rerecord")) {
			rerecord = 1;
		} else if (!strcmp(argv[i], "--turbo-every") && i + 1 < argc) {
			turbo_every = atoi(argv[++i]);
		} else if (!strcmp(argv[i], "--stall-ms") && i + 1 < argc) {
			stall_ms = strtoull(argv[++i], NULL, 10);
		} else if (!strcmp(argv[i], "--save-state") && i + 2 < argc) {
			save_state_at = strtoull(argv[++i], NULL, 10);
			save_state_path = argv[++i];
		} else if (!strcmp(argv[i], "--load-state") && i + 1 < argc) {
			load_state_path = argv[++i];
		} else if (!strcmp(argv[i], "--export-save") && i + 1 < argc) {
			export_save = argv[++i];
		} else if (!strcmp(argv[i], "--press") && i + 1 < argc && npress < 64) {
			sscanf(argv[++i], "%lu:%lu:%u", &presses[npress].start, &presses[npress].len, &presses[npress].wire);
			npress++;
		} else if (!strcmp(argv[i], "--axis") && i + 1 < argc && naxes < 64) {
			sscanf(argv[++i], "%lu:%d:%d", &axes[naxes].frame, &axes[naxes].idx, &axes[naxes].val);
			naxes++;
		} else if (!strcmp(argv[i], "--dump-domain") && i + 2 < argc && ndumps < 16) {
			dumps[ndumps].name = argv[++i];
			dumps[ndumps].out = argv[++i];
			ndumps++;
		} else {
			fprintf(stderr, "unknown argument: %s\n", argv[i]);
			return 2;
		}
	}

	size_t wlen = 0;
	uint8_t *wbuf = slurp(wbx_path, &wlen);
	/* matches waterbox.config memoryLayoutMiB: [128, 16, 16, 32, 128] */
	mb_memory_layout_template layout = {
		128ULL << 20, 16ULL << 20, 16ULL << 20, 32ULL << 20, 128ULL << 20
	};
	reader wrd = { wbuf, wlen, 0 };
	mb_return r;
	wbx_create_host(&layout, "core.wbx", buf_read, (uintptr_t)&wrd, &r);
	free(wbuf);
	fail_mb("create", &r);
	mb_host *h = (mb_host *)r.data;

	DIR *dir = opendir(work_dir);
	if (!dir) { perror(work_dir); return 1; }
	struct dirent *de;
	while ((de = readdir(dir)) != NULL) {
		if (de->d_name[0] == '.') continue;
		char full[1024];
		snprintf(full, sizeof(full), "%s/%s", work_dir, de->d_name);
		struct stat st;
		if (stat(full, &st) != 0 || !S_ISREG(st.st_mode)) continue;
		wbx_mount_file_path(h, de->d_name, full, &r);
		fail_mb(de->d_name, &r);
	}
	closedir(dir);

	wbx_activate_host(h, &r);
	fail_mb("activate", &r);

	i32fn g_Init = (i32fn)proc(h, "Init");
	ptrfn g_GetLoadError = (ptrfn)proc(h, "GetLoadError");
	framefn g_FrameAdvance = (framefn)proc(h, "FrameAdvance");
	setfn g_SetAxis = (setfn)proc(h, "SetAxis");
	voidfn_i32 g_SetRend = (voidfn_i32)proc(h, "SetRenderingEnabled");
	u64fn g_GetFrameCount = (u64fn)proc(h, "GetFrameCount");
	u64fn g_GetTicks = (u64fn)proc(h, "GetExecutedTicks");
	u64fn g_GetTime = (u64fn)proc(h, "GetMachineTimeNs");
	i32fn g_InputWasRead = (i32fn)proc(h, "InputWasRead");
	ptrfn g_GetVideoBgra = (ptrfn)proc(h, "GetVideoBgra");
	i32fn g_GetVideoW = (i32fn)proc(h, "GetVideoWidth");
	i32fn g_GetVideoH = (i32fn)proc(h, "GetVideoHeight");
	ptrfn g_GetAudio = (ptrfn)proc(h, "GetAudio");
	i32fn g_GetAudioN = (i32fn)proc(h, "GetAudioSampleCount");
	i32fn g_DomCount = (i32fn)proc(h, "GetMemoryDomainCount");
	ptrfn_i32 g_DomName = (ptrfn_i32)proc(h, "GetMemoryDomainName");
	ptrfn_i32 g_DomPtr = (ptrfn_i32)proc(h, "GetMemoryDomainPtr");
	i64fn_i32 g_DomSize = (i64fn_i32)proc(h, "GetMemoryDomainSize");
	i32fn g_SaveCount = (i32fn)proc(h, "GetSaveDataFileCount");
	ptrfn_i32 g_SaveName = (ptrfn_i32)proc(h, "GetSaveDataFileName");
	i64fn_i32 g_SaveSize = (i64fn_i32)proc(h, "GetSaveDataFileSize");
	ptrfn_i32 g_SaveBuf = (ptrfn_i32)proc(h, "GetSaveDataFileBuffer");

	if (g_Init() != 1) {
		const char *msg = (const char *)g_GetLoadError();
		fprintf(stderr, "init failed: %s\n", msg ? msg : "unknown");
		wbx_deactivate_host(h, &r);
		wbx_destroy_host(h, &r);
		return 1;
	}

	wbx_deactivate_host(h, &r);
	wbx_seal(h, &r);
	fail_mb("seal", &r);
	wbx_activate_host(h, &r);
	fail_mb("activate2", &r);

	uint64_t start_frame = 0;
	if (load_state_path) {
		size_t slen = 0;
		uint8_t *sbuf = slurp(load_state_path, &slen);
		reader srd = { sbuf, slen, 0 };
		wbx_deactivate_host(h, &r);
		wbx_load_state(h, buf_read, (uintptr_t)&srd, &r);
		free(sbuf);
		fail_mb("load_state", &r);
		wbx_activate_host(h, &r);
		fail_mb("activate3", &r);
		start_frame = g_GetFrameCount();
	}

	uint64_t video_acc = 0xcbf29ce484222325ULL;
	uint64_t audio_acc = 0xcbf29ce484222325ULL;
	uint64_t polled_frames = 0;

	for (uint64_t f = start_frame; f < frames; f++) {
		if (stall_ms > 0 && f == frames / 2) {
			struct timespec ts = { (time_t)(stall_ms / 1000), (long)((stall_ms % 1000) * 1000000UL) };
			nanosleep(&ts, NULL);
		}
		if (turbo_every > 0) {
			g_SetRend(((int)(f % (uint64_t)turbo_every) == 0) ? 1 : 0);
		}
		if (rerecord) {
			membuf mb = { NULL, 0, 0, 0 };
			wbx_deactivate_host(h, &r);
			wbx_save_state(h, mem_write, (uintptr_t)&mb, &r);
			fail_mb("rerecord save", &r);
			wbx_load_state(h, mem_read, (uintptr_t)&mb, &r);
			free(mb.b);
			fail_mb("rerecord load", &r);
			wbx_activate_host(h, &r);
			fail_mb("rerecord act", &r);
		}
		uint64_t mask = 0;
		for (int p = 0; p < npress; p++) {
			if (f >= presses[p].start && f < presses[p].start + presses[p].len)
				mask |= (1ULL << presses[p].wire);
		}
		for (int a = 0; a < naxes; a++) {
			if (axes[a].frame == f)
				g_SetAxis(axes[a].idx, axes[a].val);
		}
		g_FrameAdvance(mask);
		if (g_InputWasRead() != 0)
			polled_frames++;

		size_t vw = (size_t)g_GetVideoW();
		size_t vh = (size_t)g_GetVideoH();
		const uint8_t *fb = (const uint8_t *)g_GetVideoBgra();
		uint64_t fh = fb ? fnv1a(fb, vw * vh * 4) : 0;
		video_acc ^= fh;
		video_acc *= 0x100000001b3ULL;

		size_t ac = (size_t)g_GetAudioN();
		const uint8_t *pcm = (const uint8_t *)g_GetAudio();
		uint64_t ah = (pcm && ac) ? fnv1a(pcm, ac * 4) : fnv1a((const uint8_t *)"", 0);
		audio_acc ^= ah;
		audio_acc *= 0x100000001b3ULL;

		if (save_state_path && f + 1 == save_state_at) {
			membuf mb = { NULL, 0, 0, 0 };
			wbx_deactivate_host(h, &r);
			wbx_save_state(h, mem_write, (uintptr_t)&mb, &r);
			fail_mb("save_state", &r);
			FILE *sf = fopen(save_state_path, "wb");
			if (!sf || fwrite(mb.b, 1, mb.len, sf) != mb.len) { perror(save_state_path); return 1; }
			fclose(sf);
			free(mb.b);
			wbx_activate_host(h, &r);
			fail_mb("save_state act", &r);
		}
	}

	int nd = g_DomCount();
	printf("frames=%lu ticks=%lu time_ns=%lu polled=%lu video=%016lx audio=%016lx domains=[",
	       (unsigned long)g_GetFrameCount(),
	       (unsigned long)g_GetTicks(),
	       (unsigned long)g_GetTime(),
	       (unsigned long)polled_frames,
	       (unsigned long)video_acc,
	       (unsigned long)audio_acc);
	for (int d = 0; d < nd; d++) {
		const char *name = (const char *)g_DomName(d);
		const uint8_t *buf = (const uint8_t *)g_DomPtr(d);
		size_t sz = (size_t)g_DomSize(d);
		uint64_t dh = (buf && sz) ? fnv1a(buf, sz) : 0;
		printf("%s%s=%016lx", d ? "," : "", name ? name : "", (unsigned long)dh);
		for (int q = 0; q < ndumps; q++) {
			if (name && !strcmp(name, dumps[q].name) && buf && sz) {
				FILE *df = fopen(dumps[q].out, "wb");
				if (df) { fwrite(buf, 1, sz, df); fclose(df); }
			}
		}
	}
	printf("]\n");

	if (export_save) {
		mkdir(export_save, 0755);
		int ns = g_SaveCount();
		for (int s = 0; s < ns; s++) {
			const char *name = (const char *)g_SaveName(s);
			size_t sz = (size_t)g_SaveSize(s);
			const uint8_t *buf = (const uint8_t *)g_SaveBuf(s);
			if (name && buf && sz) {
				char outp[1024];
				snprintf(outp, sizeof(outp), "%s/%s", export_save, name);
				FILE *sf = fopen(outp, "wb");
				if (sf) { fwrite(buf, 1, sz, sf); fclose(sf); }
			}
		}
	}

	wbx_deactivate_host(h, &r);
	wbx_destroy_host(h, &r);
	return 0;
}
