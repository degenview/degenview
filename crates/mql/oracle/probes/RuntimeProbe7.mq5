// Original MT5 oracle probe 7: NormalizeDouble internals and math rounding.
int g_file = INVALID_HANDLE;
void W(const string name, const string value) { FileWriteString(g_file, name + "=" + value + "\r\n"); }
void WD(const string name, const double value) { W(name, DoubleToString(value, 16)); }
void WI(const string name, const long value) { W(name, IntegerToString(value)); }

void OnStart()
{
   g_file = FileOpen("numeric_probe.txt", FILE_WRITE | FILE_TXT | FILE_ANSI);
   if(g_file == INVALID_HANDLE) return;

   // MathRound near ties
   WD("mr.0.4999999", MathRound(0.4999999));
   WD("mr.0.49999999", MathRound(0.49999999));
   WD("mr.0.499999", MathRound(0.499999));
   WD("mr.0.499999999", MathRound(0.499999999));
   WD("mr.0.4999999999", MathRound(0.4999999999));
   WD("mr.0.49999999999", MathRound(0.49999999999));
   WD("mr.0.499999999999", MathRound(0.499999999999));
   WD("mr.0.4999999999999", MathRound(0.4999999999999));
   WD("mr.0.49999999999999", MathRound(0.49999999999999));
   WD("mr.0.499999999999999", MathRound(0.499999999999999));
   WD("mr.0.5", MathRound(0.5));
   WD("mr.1.235", MathRound(1.235));
   WD("mr.1234.999999", MathRound(1234.999999));

   // division/multiplication/parser comparisons
   WD("op.1235_div_1000", 1235.0 / 1000.0);
   WD("op.1235_mul_0.001", 1235.0 * 0.001);
   WD("op.1235_mul_powm3", 1235.0 * MathPow(10.0, -3));
   WD("op.1.235_mul_1000", 1.235 * 1000.0);
   WD("op.1.235_mul_101", 1.235 * MathPow(10.0, 2));
   WD("op.floor_1.235", MathFloor(1.235 * 1000.0 + 0.5) / 1000.0);
   WD("op.round_1.235", MathRound(1.235 * 1000.0) / 1000.0);
   WD("op.floor_1.235_mul", MathFloor(1.235 * 1000.0 + 0.5) * 0.001);
   WD("op.round_1.235_mul", MathRound(1.235 * 1000.0) * 0.001);
   WD("op.round_1.005_mul", MathRound(1.005 * 100.0) * 0.01);
   WD("op.floor_1.005_eps", MathFloor(1.005 * 100.0 + 0.5 + 0.0000001) / 100.0);
   WD("op.floor_1.005_eps2", MathFloor(1.005 * 100.0 + 0.5 + 0.000000001) / 100.0);
   WD("op.floor_004999999_eps", MathFloor(0.004999999 * 100.0 + 0.5 + 0.0000001) / 100.0);
   WD("op.floor_00499999_eps", MathFloor(0.00499999 * 100.0 + 0.5 + 0.0000001) / 100.0);

   WD("parse.1.235", StringToDouble("1.235"));
   WD("parse.1.01", StringToDouble("1.01"));
   WD("parse.2.68", StringToDouble("2.68"));
   WD("parse.1.23456789", StringToDouble("1.23456789"));
   WD("parse.1.0600000000000001", StringToDouble("1.0600000000000001"));
   WD("parse.1.2349999999999999", StringToDouble("1.2349999999999999"));

   // NormalizeDouble threshold probes at digits=2 around scaled=0.5
   string vals[] = {"0.00499999", "0.004999991", "0.004999992", "0.004999995", "0.004999998", "0.0049999985", "0.004999999", "0.0049999991", "0.0049999995", "0.0049999999", "0.00499999999", "0.005000001", "0.004999999999", "0.0049999999999", "0.00499999999999"};
   for(int i = 0; i < ArraySize(vals); i++)
   {
      double v = StringToDouble(vals[i]);
      WD("thr." + vals[i], NormalizeDouble(v, 2));
      WD("thr." + vals[i] + "_x100", v * 100.0);
   }

   // NormalizeDouble digits behavior beyond 8
   double q = 1.234567891234567;
   WD("dig.0", NormalizeDouble(q, 0));
   WD("dig.2", NormalizeDouble(q, 2));
   WD("dig.8", NormalizeDouble(q, 8));
   WD("dig.9", NormalizeDouble(q, 9));
   WD("dig.10", NormalizeDouble(q, 10));
   WD("dig.12", NormalizeDouble(q, 12));
   WD("dig.15", NormalizeDouble(q, 15));
   WD("dig.16", NormalizeDouble(q, 16));
   WD("dig.17", NormalizeDouble(q, 17));
   WD("dig.20", NormalizeDouble(q, 20));
   WD("dig.-1", NormalizeDouble(q, -1));
   WD("dig.-5", NormalizeDouble(q, -5));
   WD("dig.100", NormalizeDouble(q, 100));

   FileClose(g_file);
   Print("PROBE:done");
}
