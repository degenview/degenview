// Original conformance script: valid basics.
#property script_show_inputs
#property version "1.00"
#property description "Conformance basics"

enum Direction
{
   DIR_UP = 1,
   DIR_DOWN = -1,
   DIR_FLAT = 0
};

struct SamplePoint
{
   double x;
   double y;
};

SamplePoint MakeSamplePoint(double x, double y)
{
   SamplePoint p;
   p.x = x;
   p.y = y;
   return(p);
}

int Compare(int a, int b)
{
   if(a > b)
      return(1);
   if(a < b)
      return(-1);
   return(0);
}

void OnStart()
{
   int symbols[] = {1, 2, 3, 4, 5};
   int total = 0;
   for(int i = 0; i < ArraySize(symbols); i++)
   {
      total += symbols[i];
   }
   Direction dir = total > 10 ? DIR_UP : DIR_FLAT;
   switch(dir)
   {
      case DIR_UP:
         total = total * 2;
         break;
      case DIR_FLAT:
         total = total + 1;
         break;
      default:
         total = 0;
         break;
   }
   SamplePoint p = MakeSamplePoint(1.5, 2.5);
   string label = "total=" + IntegerToString(total) + " p=" + DoubleToString(p.x + p.y, 2);
   Print(label, " ", Compare(total, 3));
   do
   {
      total--;
   }
   while(total > 20);
   while(total < 15)
   {
      total++;
   }
}
