// Original Stage 4 oracle script: dump SmaSample buffers with the exact same EURUSD H1 bars.
void OnStart()
{
   Print("PROBE:start dump");
   string symbol = "EURUSD";
   ENUM_TIMEFRAMES tf = PERIOD_H1;
   int count = 200;
   int handle = iCustom(symbol, tf, "SmaSample", 14);
   if(handle == INVALID_HANDLE)
   {
      Print("iCustom failed ", GetLastError());
      return;
   }
   int total = Bars(symbol, tf);
   MqlRates rates[];
   double vals[];
   int nr = 0;
   int nv = 0;
   for(int tries = 0; tries < 100; tries++)
   {
      nr = CopyRates(symbol, tf, 1, count, rates);
      nv = CopyBuffer(handle, 0, 1, count, vals);
      if(nr == count && nv == count)
         break;
      Sleep(100);
   }
   int f = FileOpen("indicator_case.csv", FILE_WRITE | FILE_TXT | FILE_ANSI);
   if(f == INVALID_HANDLE)
   {
      Print("open failed ", GetLastError());
      return;
   }
   FileWriteString(f, "symbol=" + symbol + " tf=" + IntegerToString(tf) + " total=" + IntegerToString(total) + " bars=" + IntegerToString(nr) + " values=" + IntegerToString(nv) + "\r\n");
   int n = MathMin(nr, nv);
   for(int i = 0; i < n; i++)
   {
      string line = IntegerToString(rates[i].time) + "," +
                    DoubleToString(rates[i].open, 8) + "," +
                    DoubleToString(rates[i].high, 8) + "," +
                    DoubleToString(rates[i].low, 8) + "," +
                    DoubleToString(rates[i].close, 8) + "," +
                    IntegerToString(rates[i].tick_volume) + "," +
                    IntegerToString(rates[i].real_volume) + "," +
                    IntegerToString(rates[i].spread) + "," +
                    DoubleToString(vals[i], 8);
      FileWriteString(f, line + "\r\n");
   }
   FileClose(f);
   Print("indicator dump done bars=", nr, " values=", nv);
}
