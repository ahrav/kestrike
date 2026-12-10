# 1 "<built-in>" 1
#define __FIXTURE_PREDEFINED 7
# 1 "fixture.h" 2
#define ROOT 1
#define BASE (ROOT)
#define UNUSED 2
#define WANT_SUM (BASE + 1)
int declaration;
#undef UNUSED
#define PACK 1
#pragma pack(push, PACK)
#define PASTE(a, b) a ## b
#define PART_ONE 3
#define WANT_PASTED PASTE(PART_, ONE)
