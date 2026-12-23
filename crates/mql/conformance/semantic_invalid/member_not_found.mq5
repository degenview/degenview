struct Sample
{
   int value;
};
void OnStart()
{
   Sample s;
   s.value = 1;
   Print(s.missing);
}
