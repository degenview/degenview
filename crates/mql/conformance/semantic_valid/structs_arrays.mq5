// Original semantic conformance script: structs, arrays and loops.
#property script_show_inputs

struct SamplePoint
{
   double x;
   double y;
};

void OnStart()
{
   SamplePoint p;
   p.x = 1.5;
   p.y = 2.5;
   SamplePoint q = {3.0, 4.0};
   double values[];
   ArrayResize(values, 3);
   values[0] = p.x + q.x;
   values[1] = p.y + q.y;
   values[2] = p.x + p.y;
   int i = 0;
   while(i < 3)
   {
      Print(DoubleToString(values[i], 2));
      i++;
   }
   for(int j = 0; j < 2; j++)
      values[j] += 1.0;
   Print(DoubleToString(values[0] + values[1], 2));
}
