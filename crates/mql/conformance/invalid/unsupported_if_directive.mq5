// Invalid in MQL5: #if is not part of the preprocessor (MetaEditor error 109).
#define VALUE 1
#if defined(VALUE)
int x = 1;
#else
int x = 2;
#endif
void OnStart()
{
   Print(x);
}
