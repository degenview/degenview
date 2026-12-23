// Original conformance script: valid preprocessor use.
#property script_show_inputs

#define LIMIT 8
#define DOUBLE(x) ((x) * 2)
#define JOIN(a, b) a##b
#define ADD_BASE(v) (v + LIMIT)

#ifdef LIMIT
int g_limit = LIMIT;
#else
int g_limit = 0;
#endif

#ifndef MISSING_MACRO
int g_present = 1;
#endif

#undef LIMIT
#define LIMIT 12

#ifdef LIMIT
int g_large = 1;
#else
int g_large = 0;
#endif

void OnStart()
{
   int JOIN(local, Value) = DOUBLE(g_limit) + ADD_BASE(1);
   int localValue2 = localValue + g_present + g_large;
   string text = "a" "b";
   string escaped = "line\n\ttab \"quoted\" \\slash";
   color c = C'16,32,255';
   datetime d = D'2026.12.23 11:30:59';
   int bits = B'1010';
   Print(localValue2, " ", text, " ", escaped, " ", c, " ", d, " ", bits);
}
