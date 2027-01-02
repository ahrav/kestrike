/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * The ABI test's C host. It loads the shared object its one argument names,
 * an absolute path with no link and no line feed in it, looks up
 * `kestrike_version`, closes
 * the handle and loads the object a second time. It prints three lines:
 * `closed <answer>`, what dlclose returned; `mapped <0 or 1>`, whether its
 * own map, /proc/self/maps, still names the object behind the close; and
 * `same <0 or 1>`, whether the object stayed mapped and the second load gave
 * the first one's handle and the first one's address of the call. The two
 * are compared only where it stayed mapped: behind an unload the first
 * load's pointers have no value to compare. The map is compared with the
 * argument as a path, byte for byte, and not as a file by its device and
 * number: two paths of one file read as two, so an object reached through
 * a link reads as not mapped, and so does one under a path that holds a
 * line feed, which the map writes as an escape. A failed load,
 * lookup or read of
 * the map prints its reason on standard error and exits 1.
 */

#include <dlfcn.h>
#include <stdio.h>
#include <string.h>

/*
 * Whether a line of the process's map ends with `path`: 1 or 0, or -1 where
 * the map cannot be read.
 */
static int mapped(const char *path)
{
	FILE *maps = fopen("/proc/self/maps", "r");
	size_t named = strlen(path);
	char line[8192];
	int found = 0;

	if (maps == NULL) {
		return -1;
	}
	while (fgets(line, sizeof line, maps) != NULL) {
		size_t length = strcspn(line, "\n");

		if (length >= named && strncmp(line + length - named, path, named) == 0) {
			found = 1;
		}
	}
	if (ferror(maps)) {
		found = -1;
	}
	fclose(maps);
	return found;
}

int main(int argc, char **argv)
{
	void *first, *second, *call, *again;
	int closed, held;

	if (argc != 2) {
		fprintf(stderr, "host: one argument, the object's path\n");
		return 1;
	}
	first = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
	call = first == NULL ? NULL : dlsym(first, "kestrike_version");
	if (call == NULL) {
		fprintf(stderr, "host: the first load: %s\n", dlerror());
		return 1;
	}
	closed = dlclose(first);
	held = mapped(argv[1]);
	if (held < 0) {
		fprintf(stderr, "host: /proc/self/maps could not be read\n");
		return 1;
	}
	second = dlopen(argv[1], RTLD_NOW | RTLD_LOCAL);
	again = second == NULL ? NULL : dlsym(second, "kestrike_version");
	if (again == NULL) {
		fprintf(stderr, "host: the second load: %s\n", dlerror());
		return 1;
	}
	printf("closed %d\nmapped %d\nsame %d\n", closed, held,
	       held && second == first && again == call);
	return 0;
}
