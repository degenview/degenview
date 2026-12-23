struct Sample
{
   int value;
};
int Helper(int a)
{
   return(a);
}
void OnStart()
{
   Sample s;
   s.value = 1;
   int x = Helper(s);
   Print(x);
}
