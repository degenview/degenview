// Original MT5 oracle probe 4: remaining formatting thresholds, normalization, arrays, string methods.
int g_file = INVALID_HANDLE;

void W(const string name, const string value) { FileWriteString(g_file, name + "=" + value + "\r\n"); }
void WD(const string name, const double value) { W(name + ".fix16", DoubleToString(value, 16)); }
void WI(const string name, const long value) { W(name, IntegerToString(value)); }
void WS(const string name, const string value)
{
   string clean = value;
   StringReplace(clean, "\r", "\\r");
   StringReplace(clean, "\n", "\\n");
   W(name, "\"" + clean + "\"");
}
string ShowColor(const color c) { return ColorToString(c, false) + "/" + ColorToString(c, true); }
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
   if(g_file == INVALID_HANDLE) { Print("probe file open failed ", GetLastError()); return; }

   // --- Default Print double formatting edge cases ---
   Print("PROBE:p4a:", 1.2e-7, "|", 1.23e-7, "|", 1.234e-7, "|", 1.2345e-7, "|", 1.23456789e-7, "|", 1.23456789012345e-7, "|", 0.0000012345, "|", 0.00000012345, "|", 0.000000012345, "|", 0.0000000012345, "|", 0.00000000012345);
   Print("PROBE:p4b:", 1.2e-9, "|", 1.2e-10, "|", 1.23e-8, "|", 1.23e-9, "|", 1.23e-10, "|", 9.9e-9, "|", 9.9e-10, "|", 1.2345678901234567e-1, "|", 1.2345678901234567e-2, "|", 1.2345678901234567e-3, "|", 1.2345678901234567e-4, "|", 1.2345678901234567e-5, "|", 1.2345678901234567e-6, "|", 1.2345678901234567e-7);
   Print("PROBE:p4c:", 99999999999999980.0, "|", 99999999999999990.0, "|", 100000000000000000.0, "|", 123456789012345680.0, "|", 99999999999999980.0, "|", 123456789012345670.0, "|", 99999999999999980000.0);

   // --- NormalizeDouble more ---
   WD("norm4.1234567891_-1", NormalizeDouble(1.234567891, -1));
   WD("norm4.1234567891_0", NormalizeDouble(1.234567891, 0));
   WD("norm4.1234567891_8", NormalizeDouble(1.234567891, 8));
   WD("norm4.1234567891_9", NormalizeDouble(1.234567891, 9));
   WD("norm4.1234567891_15", NormalizeDouble(1.234567891, 15));
   double low = StringToDouble("1.0049999999999999");
   double high = StringToDouble("1.0050000000000001");
   WD("norm4.low_2", NormalizeDouble(low, 2));
   WD("norm4.high_2", NormalizeDouble(high, 2));
   WD("norm4.low_fix", low);
   WD("norm4.high_fix", high);
   WD("norm4.4.9e-9_8", NormalizeDouble(0.0000000049, 8));
   WD("norm4.5.1e-9_8", NormalizeDouble(0.0000000051, 8));
   WD("norm4.neg_0.000000001_8", NormalizeDouble(-0.000000001, 8));
   WD("norm4.0.005_2", NormalizeDouble(0.005, 2));
   WD("norm4.0.004999999_2", NormalizeDouble(0.004999999, 2));

   // --- Array dynamic behavior ---
   double dyn_empty[];
   double src[] = {1, 2, 3, 4};
   WS("arr4.dyn_empty.is_dynamic", ArrayIsDynamic(dyn_empty) ? "true" : "false");
   int r1 = ArrayResize(dyn_empty, 3);
   WI("arr4.resize_3.result", r1);
   WI("arr4.resize_3.last_error", GetLastError());
   ResetLastError();
   int r2 = ArrayResize(dyn_empty, -1);
   WI("arr4.resize_neg.result", r2);
   WI("arr4.resize_neg.last_error", GetLastError());
   ResetLastError();
   int r3 = ArrayResize(dyn_empty, 0);
   WI("arr4.resize_zero.result", r3);
   WI("arr4.resize_zero.last_error", GetLastError());
   ResetLastError();
   WS("arr4.set_series.dyn_true", ArraySetAsSeries(dyn_empty, true) ? "true" : "false");
   WS("arr4.set_series.dyn_false", ArraySetAsSeries(dyn_empty, false) ? "true" : "false");
   double fixed3[3] = {1, 2, 3};
   WS("arr4.set_series.fixed_true", ArraySetAsSeries(fixed3, true) ? "true" : "false");
   WI("arr4.set_series.fixed_index0", (long)fixed3[0]);
   WS("arr4.set_series.fixed_false", ArraySetAsSeries(fixed3, false) ? "true" : "false");
   double dyn_copy[];
   int rc = ArrayCopy(dyn_copy, src, 1, 0, 4);
   WI("arr4.copy_dyn_dst1.count", rc);
   WI("arr4.copy_dyn_dst1.size", ArraySize(dyn_copy));
   WS("arr4.copy_dyn_dst1.vals", DumpArray(dyn_copy));
   double static_copy_dst[3];
   ArrayInitialize(static_copy_dst, 7);
   int rc2 = ArrayCopy(static_copy_dst, src);
   WI("arr4.copy_static.count", rc2);
   WS("arr4.copy_static.vals", DumpArray(static_copy_dst));
   double dyn_free[];
   ArrayResize(dyn_free, 3);
   ArrayFree(dyn_free);
   WI("arr4.free_dyn.size", ArraySize(dyn_free));
   WI("arr4.free_dyn.is_dynamic", ArrayIsDynamic(dyn_free) ? 1 : 0);
   ArrayFree(fixed3);
   WI("arr4.free_fixed.size", ArraySize(fixed3));
   WI("arr4.free_fixed.last_error", GetLastError());
   ResetLastError();
   WS("arr4.free_fixed.vals", DumpArray(fixed3));

   // --- StringToColor parsing ---
   WS("sc4.256,0,0", ShowColor(StringToColor("256,0,0")));
   WS("sc4.300,2,3", ShowColor(StringToColor("300,2,3")));
   WS("sc4.-1,2,3", ShowColor(StringToColor("-1,2,3")));
   WS("sc4.0x1A", ShowColor(StringToColor("0x1A")));
   WS("sc4.0x1A,2,3", ShowColor(StringToColor("0x1A,2,3")));
   WS("sc4.1_2_3_spaces", ShowColor(StringToColor("1 2 3")));
   WS("sc4.lower_named", ShowColor(StringToColor("clrdodgerblue")));
   WS("sc4.spaces_named", ShowColor(StringToColor(" clrRed ")));
   WS("sc4.spaces_rgb", ShowColor(StringToColor("255, 0, 0")));
   WS("sc4.semicolon", ShowColor(StringToColor("255;0;0")));
   WS("sc4.0x0000FF", ShowColor(StringToColor("0x0000FF")));
   WS("sc4.16711680", ShowColor(StringToColor("16711680")));
   WS("sc4.one_two", ShowColor(StringToColor("1,2")));
   WS("sc4.empty_component", ShowColor(StringToColor("1,,3")));
   WS("sc4.octal", ShowColor(StringToColor("010,020,030")));

   // --- PrintFormat extra ---
   PrintFormat("PROBE:p4fmt:%o|%#x|%G|%.3g|%.3g|%.3g|% d|%+f|%8.2f|%-8.2f|%08d|%d|%x", 8, 255, 0.00001, 1234.5678, 0.000123456, 9.99999, 42, 1.5, 12.345, 12.345, -42, -42, -1);
   PrintFormat("PROBE:p4fmt2:[%10s]|[%-10s]|[%.3s]|%e|%E", "abc", "abc", "abcdef", -0.00012345, 12345.6789);

   FileClose(g_file);
   Print("PROBE:done");
}
