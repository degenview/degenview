// Original semantic conformance script: MQL5 implicit string/number conversions.
#property script_show_inputs

void OnStart()
{
   int number = "42";
   string text = 7;
   double ratio = "1.5";
   bool flag = 1;
   Print(number, " ", text, " ", DoubleToString(ratio, 2), " ", flag);
}
