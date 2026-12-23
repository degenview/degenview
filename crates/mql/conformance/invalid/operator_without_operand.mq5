// Invalid: missing operand in an expression after assignment.
void OnStart()
{
   int a = 1;
   int b = 2;
   a = a + ;
   Print(b);
}
