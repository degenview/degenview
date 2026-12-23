// Original MT5 oracle probe for stage 3 numeric, conversion, string and date edge cases.
// Writes key=value lines to MQL5\Files\numeric_probe.txt and prints a few Print() lines to the
// terminal journal. Never places orders, reads accounts or touches the network.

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

void OnStart()
{
   g_file = FileOpen("numeric_probe.txt", FILE_WRITE | FILE_TXT | FILE_ANSI);
   if(g_file == INVALID_HANDLE)
   {
      Print("probe file open failed ", GetLastError());
      return;
   }

   // Integer division, modulo and MathMod signs.
   WI("div.7_2", 7 / 2);
   WI("div.-7_2", -7 / 2);
   WI("div.7_-2", 7 / -2);
   WI("mod.7_2", 7 % 2);
   WI("mod.-7_2", -7 % 2);
   WI("mod.7_-2", 7 % -2);
   WD("mathmod.-7_2", MathMod(-7.0, 2.0));
   WD("mathmod.7_-2", MathMod(7.0, -2.0));
   WD("mathmod.7.5_2", MathMod(7.5, 2.0));

   // Casts and widths.
   int big = 2147483647;
   int wrapped = big + 1;
   WI("cast.int_overflow", wrapped);
   WI("cast.char_300", (int)((char)300));
   WI("cast.uchar_-1", (int)((uchar)-1));
   WI("cast.short_70000", (int)((short)70000));
   WI("cast.int_3.99", (int)3.99);
   WI("cast.int_-3.99", (int)-3.99);
   WI("cast.int_1.5", (int)1.5);
   WI("cast.int_-1.5", (int)-1.5);
   uint u = (uint)-1;
   ulong ul = (ulong)-1;
   WI("cast.uint_-1", (long)u);
   WI("cast.ulong_-1_as_long", (long)ul);

   // Double formatting and rounding.
   W("dts.1.5_0", DoubleToString(1.5, 0));
   W("dts.1.5_2", DoubleToString(1.5, 2));
   W("dts.1.23456789_8", DoubleToString(1.23456789, 8));
   W("dts.1.23456789_3", DoubleToString(1.23456789, 3));
   W("dts.2.5_0", DoubleToString(2.5, 0));
   W("dts.-2.5_0", DoubleToString(-2.5, 0));
   W("dts.1.005_2", DoubleToString(1.005, 2));
   W("dts.1e-7_8", DoubleToString(1e-7, 8));
   W("dts.1e20_8", DoubleToString(1e20, 8));
   W("dts.-0.0_2", DoubleToString(-0.0, 2));
   W("dts.1.2345_sci2", DoubleToString(1.2345, -2));
   WD("norm.1.23456_3", NormalizeDouble(1.23456, 3));
   WD("norm.2.5_0", NormalizeDouble(2.5, 0));
   WD("norm.-2.5_0", NormalizeDouble(-2.5, 0));
   WD("norm.1.005_2", NormalizeDouble(1.005, 2));
   WD("norm.one_third_8", NormalizeDouble(1.0 / 3.0, 8));
   WD("round.2.5", MathRound(2.5));
   WD("round.-2.5", MathRound(-2.5));
   WD("round.0.5", MathRound(0.5));
   WD("round.-0.5", MathRound(-0.5));
   WD("round.1.49", MathRound(1.49));
   WD("round.1.5", MathRound(1.5));
   WD("mathabs.-3.5", MathAbs(-3.5));
   WD("mathmax.2_5", MathMax(2, 5));
   WD("mathpow.2_10", MathPow(2, 10));

   // String conversion and indexing.
   WI("sti.-42abc", StringToInteger("  -42abc"));
   WI("sti.abc", StringToInteger("abc"));
   WI("sti.42.9", StringToInteger("42.9"));
   WD("std.1.5e2xyz", StringToDouble(" 1.5e2xyz"));
   WD("std.abc", StringToDouble("abc"));
   WS("its.42_5_0", IntegerToString(42, 5, '0'));
   WS("its.-7_4", IntegerToString(-7, 4));
   WS("substr", StringSubstr("abcdef", 1, 3));
   WI("find.bc_from2", StringFind("abcabc", "bc", 2));
   WI("find.missing", StringFind("abc", "z"));
   string replaced = "abcabc";
   int replace_count = StringReplace(replaced, "bc", "X");
   WI("replace.count", replace_count);
   WS("replace.text", replaced);
   string parts[];
   int split_count = StringSplit("a,b,,c", ',', parts);
   WI("split.count", split_count);
   for(int i = 0; i < split_count; i++)
      WS("split." + IntegerToString(i), parts[i]);
   string unicode = ShortToString(945) + ShortToString(946);
   WI("strlen.unicode", StringLen(unicode));
   WI("strgetchar.1", StringGetCharacter(unicode, 1));
   WS("chartostr.65", CharToString(65));

   // Date and time.
   datetime stamp = D'2026.12.23 11:30:59';
   WS("tostr.default", TimeToString(stamp));
   WS("tostr.date", TimeToString(stamp, TIME_DATE));
   WS("tostr.date_minutes", TimeToString(stamp, TIME_DATE | TIME_MINUTES));
   WS("tostr.date_seconds", TimeToString(stamp, TIME_DATE | TIME_SECONDS));
   WI("strtotime", (long)StringToTime("2026.12.23 11:30:59"));
   WI("dt.seconds", (long)(D'2026.12.23 11:30:59' - D'2026.12.23 11:30:00'));
   MqlDateTime dt;
   TimeToStruct(stamp, dt);
   WI("dt.year", dt.year);
   WI("dt.mon", dt.mon);
   WI("dt.day", dt.day);
   WI("dt.hour", dt.hour);
   WI("dt.min", dt.min);
   WI("dt.sec", dt.sec);
   WI("dt.dow", dt.day_of_week);
   WI("dt.doy", dt.day_of_year);
   datetime rebuilt = StructToTime(dt);
   WI("dt.rebuilt_delta", (long)(rebuilt - stamp));

   // Arrays.
   int arr[] = {3, 1, 3, 2};
   WI("arr.max_idx", ArrayMaximum(arr, 0, WHOLE_ARRAY));
   WI("arr.min_idx", ArrayMinimum(arr, 0, WHOLE_ARRAY));
   WI("arr.max_idx_start1", ArrayMaximum(arr, 1, WHOLE_ARRAY));
   int bsearch[] = {1, 2, 3, 4};
   WI("arr.bsearch_3", ArrayBsearch(bsearch, 3));
   WI("arr.bsearch_5", ArrayBsearch(bsearch, 5));
   WI("arr.bsearch_0", ArrayBsearch(bsearch, 0));
   double sorted[] = {3.5, -1.0, 2.0, 2.0};
   ArraySort(sorted);
   WS("arr.sort", DoubleToString(sorted[0], 1) + "," + DoubleToString(sorted[1], 1) + "," + DoubleToString(sorted[2], 1) + "," + DoubleToString(sorted[3], 1));
   double source[] = {10, 20, 30};
   double dest[5];
   ArrayInitialize(dest, 7);
   int copied = ArrayCopy(dest, source, 1, 1, 2);
   WI("arr.copy_count", copied);
   WS("arr.dest", DoubleToString(dest[0], 0) + "," + DoubleToString(dest[1], 0) + "," + DoubleToString(dest[2], 0) + "," + DoubleToString(dest[3], 0) + "," + DoubleToString(dest[4], 0));
   int series[];
   ArrayResize(series, 3);
   series[0] = 10;
   series[1] = 20;
   series[2] = 30;
   ArraySetAsSeries(series, true);
   WI("arr.series0", series[0]);
   WI("arr.series2", series[2]);
   ArraySetAsSeries(series, false);
   WI("arr.nonseries0", series[0]);

   // Color string forms.
   WS("color.to_string_false", ColorToString(C'16,32,255', false));
   WS("color.to_string_true", ColorToString(C'16,32,255', true));
   WS("color.to_string_clrred", ColorToString(clrRed, false));
   WS("color.to_string_clrred_true", ColorToString(clrRed, true));
   WS("color.string_to_color", ColorToString(StringToColor("16,32,255"), false));
   WS("color.string_to_color_hex", ColorToString(StringToColor("0x00FF2010"), false));

   // Print formats in the journal.
   Print("PROBE:print:", 1.5, "|", 1.0, "|", 1.0 / 3.0, "|", 1e20, "|", -0.0);
   Print("PROBE:bool:", true, "|", false, "|", 42, "|", C'16,32,255');
   PrintFormat("PROBE:fmt:%d|%i|%u|%.2f|%s|%x|%X|%%", 42, -7, 12, 1.235, "hi", 255, 255);

   FileClose(g_file);
   Print("PROBE:done");
}
