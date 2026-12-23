// Original MT5 oracle probe 2: time constants/modes, arrays, colors, formatting edges.
int g_file = INVALID_HANDLE;

void W(const string name, const string value)
{
   FileWriteString(g_file, name + "=" + value + "\r\n");
}

void WD(const string name, const double value)
{
   W(name + ".fix16", DoubleToString(value, 16));
   W(name + ".sci16", DoubleToString(value, -16));
}

void WI(const string name, const long value)
{
   W(name, IntegerToString(value));
}

void WS(const string name, const string value)
{
   string clean = value;
   StringReplace(clean, "\r", "\\r");
   StringReplace(clean, "\n", "\\n");
   W(name, "\"" + clean + "\"");
}

string DumpArray(const double &a[])
{
   string out = "[";
   for(int i = 0; i < ArraySize(a); i++)
   {
      if(i > 0) out += ",";
      out += DoubleToString(a[i], 1);
   }
   return out + "]";
}

void OnStart()
{
   g_file = FileOpen("numeric_probe.txt", FILE_WRITE | FILE_TXT | FILE_ANSI);
   if(g_file == INVALID_HANDLE)
   {
      Print("probe file open failed ", GetLastError());
      return;
   }

   // --- constants and TimeToString modes ---
   WI("const.TIME_DATE", TIME_DATE);
   WI("const.TIME_MINUTES", TIME_MINUTES);
   WI("const.TIME_SECONDS", TIME_SECONDS);
   WI("const.WHOLE_ARRAY", WHOLE_ARRAY);
   datetime stamp = D'2026.12.23 11:30:59';
   WS("tostr.default", TimeToString(stamp));
   for(int m = 0; m <= 7; m++)
      WS("tostr.mode" + IntegerToString(m), TimeToString(stamp, m));
   WS("tostr.TIME_DATE_MINUTES", TimeToString(stamp, TIME_DATE | TIME_MINUTES));
   WS("tostr.TIME_DATE_SECONDS", TimeToString(stamp, TIME_DATE | TIME_SECONDS));
   WS("tostr.TIME_MINUTES_SECONDS", TimeToString(stamp, TIME_MINUTES | TIME_SECONDS));

   // --- StringToTime forms ---
   WI("strtotime.dateonly", (long)StringToTime("2026.12.23"));
   WI("strtotime.minutes", (long)StringToTime("2026.12.23 11:30"));
   WI("strtotime.spaces", (long)StringToTime("  2026.12.23   11:30:59  "));
   WI("strtotime.empty", (long)StringToTime(""));
   WI("strtotime.bad", (long)StringToTime("not a date"));
   WI("strtotime.short", (long)StringToTime("2026"));
   WI("strtotime.slashes", (long)StringToTime("2026/12/23 11:30:59"));
   WI("strtotime.iso", (long)StringToTime("2026-12-23 11:30:59"));

   // --- ArrayBsearch ---
   int uniq[] = {1, 3, 5, 7};
   for(int x = 0; x <= 8; x++)
      WI("bsearch.uniq." + IntegerToString(x), ArrayBsearch(uniq, x));
   int dup[] = {1, 2, 2, 2, 3};
   for(int x = 0; x <= 4; x++)
      WI("bsearch.dup." + IntegerToString(x), ArrayBsearch(dup, x));
   double darr[] = {0.5, 1.5, 2.5};
   WD("bsearch.d0", ArrayBsearch(darr, 0.0));
   WD("bsearch.d1", ArrayBsearch(darr, 1.0));
   WD("bsearch.d2", ArrayBsearch(darr, 2.0));
   WD("bsearch.d3", ArrayBsearch(darr, 3.0));

   // --- ArrayCopy sizing ---
   double src[] = {1, 2, 3, 4};
   double small[3];
   ArrayInitialize(small, 9);
   int copy_small = ArrayCopy(small, src);
   WI("copy.small.count", copy_small);
   WS("copy.small.vals", DumpArray(small));
   double big[5];
   ArrayInitialize(big, 9);
   int copy_big = ArrayCopy(big, src, 2, 1, 2);
   WI("copy.big.count", copy_big);
   WS("copy.big.vals", DumpArray(big));
   double big2[5];
   ArrayInitialize(big2, 9);
   int copy_over = ArrayCopy(big2, src, 4, 0, 3);
   WI("copy.over.count", copy_over);
   WS("copy.over.vals", DumpArray(big2));
   double dyn[];
   int copy_dyn = ArrayCopy(dyn, src);
   WI("copy.dyn.count", copy_dyn);
   WI("copy.dyn.size", ArraySize(dyn));
   WS("copy.dyn.vals", DumpArray(dyn));

   // --- Colors ---
   Print("PROBE:color:", C'16,32,255', "|", clrRed, "|", C'255,255,255', "|", clrBlack);
   WS("color.clrred.false", ColorToString(clrRed, false));
   WS("color.clrred.true", ColorToString(clrRed, true));
   WS("color.dodger.false", ColorToString(clrDodgerBlue, false));
   WS("color.dodger.true", ColorToString(clrDodgerBlue, true));
   WS("color.tomato.true", ColorToString(clrTomato, true));
   WS("color.gray.true", ColorToString(clrGray, true));
   WS("color.silver.true", ColorToString(clrSilver, true));
   WS("color.white.true", ColorToString(clrWhite, true));
   WS("color.black.true", ColorToString(clrBlack, true));
   WS("color.named.str.red", ColorToString(StringToColor("255,0,0"), true));
   WS("color.named.str.clrred", ColorToString(StringToColor("clrRed"), true));
   WS("color.named.str.hex", ColorToString(StringToColor("0x00FF2010"), false));
   WS("color.named.str.hex2", ColorToString(StringToColor("0x000000FF"), false));
   string color_as_string = clrRed;
   WS("color.assign.red", color_as_string);
   WS("color.assign.white", (string)clrWhite);

   // --- DoubleToString and NormalizeDouble details ---
   string dts_names[] = {"1e-7_8", "1e-7_7", "1e-7_10", "1.25_1", "1.35_1", "1.005_2", "1.015_2", "2.675_2", "2.5_0", "-2.5_0", "0.5_0", "-0.5_0", "0.0_2", "-0.0_2"};
   double dts_vals[] = {1e-7, 1e-7, 1e-7, 1.25, 1.35, 1.005, 1.015, 2.675, 2.5, -2.5, 0.5, -0.5, 0.0, -0.0};
   int dts_digits[] = {8, 7, 10, 1, 1, 2, 2, 2, 0, 0, 0, 0, 2, 2};
   for(int i = 0; i < ArraySize(dts_vals); i++)
      WS("dts." + dts_names[i], DoubleToString(dts_vals[i], dts_digits[i]));
   WS("dts.neg1_12345", DoubleToString(1.2345, -1));
   WS("dts.neg2_12345", DoubleToString(1.2345, -2));
   WS("dts.neg4_00012345", DoubleToString(0.0012345, -4));
   WS("dts.neg2_123456789", DoubleToString(123456789.0, -2));
   WS("dts.neg2_zero", DoubleToString(0.0, -2));
   WS("dts.neg2_neg", DoubleToString(-1.2345, -2));
   WS("dts.pos17", DoubleToString(1.0 / 3.0, 17));
   WS("dts.pos18", DoubleToString(1.0 / 3.0, 18));
   WS("dts.pos20", DoubleToString(1.0 / 3.0, 20));
   WS("dts.neg17", DoubleToString(1.0 / 3.0, -17));

   WS("dts.literal_12345_-2", DoubleToString(1.2345, -2));
   WI("mathround.neg0.49", (long)(MathRound(-0.49) < 0 ? -1 : MathRound(-0.49) > 0 ? 1 : 0));
   WD("mathround.25", MathRound(2.5));
   WD("mathround.-25", MathRound(-2.5));

   double norm_vals[] = {1.005, 1.015, 1.025, 1.045, 1.055, 2.675, 0.125, 0.375, -1.005, -2.675};
   string norm_names[] = {"1.005", "1.015", "1.025", "1.045", "1.055", "2.675", "0.125", "0.375", "-1.005", "-2.675"};
   for(int i = 0; i < ArraySize(norm_vals); i++)
      WD("norm.var2." + norm_names[i], NormalizeDouble(norm_vals[i], 2));
   string parse_inputs[] = {"1.005", "1.015", "1.025", "2.675", "0.125"};
   for(int i = 0; i < ArraySize(parse_inputs); i++)
   {
      double parsed = StringToDouble(parse_inputs[i]);
      WD("norm.parsed2." + parse_inputs[i], NormalizeDouble(parsed, 2));
      WD("norm.parsed0." + parse_inputs[i], NormalizeDouble(parsed, 0));
   }
   WD("norm.lit.1.005_2", NormalizeDouble(1.005, 2));
   WD("norm.lit.1.005_0", NormalizeDouble(1.005, 0));
   WD("norm.lit.1.23456789_3", NormalizeDouble(1.23456789, 3));
   WD("norm.lit.1.23456789_8", NormalizeDouble(1.23456789, 8));
   WD("norm.lit.1.23456789_9", NormalizeDouble(1.23456789, 9));
   WD("norm.lit.1.23456789_-1", NormalizeDouble(1.23456789, -1));
   WD("norm.lit.-0.0001_2", NormalizeDouble(-0.0001, 2));
   WD("norm.lit.999999.999_2", NormalizeDouble(999999.999, 2));

   // --- String conversions ---
   WI("sti.hex", StringToInteger("0x10"));
   WI("sti.zero_pad", StringToInteger("010"));
   WI("sti.plus", StringToInteger("+7"));
   WI("sti.inner_space", StringToInteger(" - 42"));
   WI("sti.exp", StringToInteger("1e3"));
   WI("sti.overflow", StringToInteger("9223372036854775808"));
   WD("std.dot5", StringToDouble(".5"));
   WD("std.5dot", StringToDouble("5."));
   WD("std.comma", StringToDouble("1,5"));
   WD("std.exp_bare", StringToDouble("1.5e"));
   WD("std.negative_exp", StringToDouble("  -3.2e-1xyz"));
   WD("std.nan", StringToDouble("nan"));
   WD("std.inf", StringToDouble("inf"));
   WD("std.hex", StringToDouble("0x10"));

   // --- Default double formatting lines in the journal ---
   Print("PROBE:defaults:", 0.0, "|", -0.0, "|", 1.0, "|", 1.5, "|", 1e-4, "|", 1e-5, "|", 1e-6, "|", 1e-7, "|", 1e15, "|", 1e16, "|", 1e20, "|", 1e21, "|", 123456789012345.0, "|", 1234567890123456.0, "|", 0.1 + 0.2, "|", 3.141592653589793, "|", 1.0 / 3.0);
   double z = StringToDouble("0.0");
   Print("PROBE:specials:", MathSqrt(-1.0), "|", 1.0 / z, "|", -1.0 / z);
   PrintFormat("PROBE:fmt2:%g|%e|%.3e|%5d|%-5d|%05d|%+d|%5.2f|%c|%s", 1.23456789, 1.23456789, 1.23456789, 42, 42, 42, 42, 1.235, 65, "hi");
   PrintFormat("PROBE:fmt3:%.0f|%.0f|%.1f|%.1f|%8.3f|%-8.3f|%g|%g", 2.5, -2.5, 1.25, 1.35, 1.2345, 1.2345, 0.00001, 1e20);

   FileClose(g_file);
   Print("PROBE:done");
}
