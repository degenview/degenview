// Original conformance script: valid arrays, strings and literals.
#property script_show_inputs

void OnStart()
{
   int fixed[4] = {1, 2, 3, 4};
   double dynamic[];
   ArrayResize(dynamic, 5);
   for(int i = 0; i < 5; i++)
      dynamic[i] = i * 0.5;
   string text = "Hello " + "MQL5";
   int length = StringLen(text);
   string piece = StringSubstr(text, 0, 5);
   bool found = StringFind(text, "MQL") >= 0;
   char ch = 'A';
   ushort wide = '\x263A';
   int hex = 0x2A;
   int binary = B'1100';
   double scientific = 1.25e-2;
   datetime epoch = D'1970.01.01 00:00:00';
   color red = C'255,0,0';
   Print(length, " ", piece, " ", found, " ", ch, " ", wide, " ", hex, " ", binary);
   Print(DoubleToString(scientific, 4), " ", epoch, " ", red, " ", fixed[1] + dynamic[1]);
}
