/* SPDX-License-Identifier: BSD-3-Clause */

/*
 * Use LD_PRELOAD to interpose getauxval(). The compile defines HIDDEN, which can combine HWCAP_
 * flags from <asm/hwcap.h>.
 */

#define _GNU_SOURCE
#include <dlfcn.h>
#include <sys/auxv.h>

#include <asm/hwcap.h>

unsigned long getauxval(unsigned long type)
{
	unsigned long (*next)(unsigned long) =
		(unsigned long (*)(unsigned long))dlsym(RTLD_NEXT, "getauxval");
	unsigned long word = next(type);

	return type == AT_HWCAP ? word & ~(unsigned long)(HIDDEN) : word;
}
