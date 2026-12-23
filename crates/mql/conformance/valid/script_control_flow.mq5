// Original conformance script: valid control flow and operators.
#property script_show_inputs
#property version "1.00"

int Accumulate(int count)
{
   int total = 0;
   for(int i = 0; i < count; i++)
   {
      if(i == 2)
         continue;
      if(i == 7)
         break;
      total += i * 2 - (i + 1) / 2;
   }
   int j = count;
   while(j > 0)
   {
      total ^= j;
      j--;
   }
   do
   {
      total += 1;
   }
   while(total < 0);
   total = (total > 10) ? total - 5 : total + 5;
   total += (int)3.9;
   total <<= 1;
   total >>= 1;
   bool ok = (total > 0) && !(total == 7) || (total < 100);
   if(ok)
      total = ~total & 0xFFFF;
   return(total);
}

void OnStart()
{
   int result = Accumulate(10);
   int a = 1;
   int b = a++;
   int c = ++a;
   int d = a--;
   int e = --a;
   Print(result, " ", a, " ", b, " ", c, " ", d, " ", e);
}
