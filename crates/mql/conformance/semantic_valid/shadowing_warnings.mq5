// Original semantic conformance script: shadowing diagnostics measured against MetaEditor.
#property script_show_inputs

int GlobalValue = 1;

void Helper(int GlobalValue)
{
   Print(GlobalValue);
}

void OnStart()
{
   int GlobalValue = 2;
   {
      int GlobalValue = 3;
      Print(GlobalValue);
   }
   int Period = 5;
   Print(GlobalValue, Period);
}

void Nested()
{
   int outer = 1;
   {
      int outer = 2;
      Print(outer);
   }
   int _Digits = 5;
   Print(outer, _Digits);
}
