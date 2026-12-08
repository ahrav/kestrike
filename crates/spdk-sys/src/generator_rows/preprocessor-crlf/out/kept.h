# 1 "<built-in>" 1

# 1 "fixture.h" 2
#define ROOT 1
#define BASE (ROOT)

#define WANT_SUM (BASE + 1)
int declaration;
#undef UNUSED
#define PACK 1
#pragma pack(push, PACK)
#define PASTE(a, b) a ## b
#define PART_ONE 3
#define WANT_PASTED PASTE(PART_, ONE)