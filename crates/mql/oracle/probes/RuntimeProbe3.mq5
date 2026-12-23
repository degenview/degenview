// Original MT5 oracle probe 3: formatting thresholds, rounding edges, color names, array sizes.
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

   // --- Default Print double formatting thresholds (journal lines) ---
   Print("PROBE:big:", 1e16, "|", 1e17, "|", 1e18, "|", 1e19, "|", 1e20, "|", 1e21, "|", 1.2345678901234567e16, "|", 1.2345678901234567e17, "|", 1.2345678901234567e18, "|", 1.2345678901234567e19, "|", 1.2345678901234567e20, "|", 9.999999999999999e19, "|", 1.7976931348623157e308);
   Print("PROBE:small:", 1e-7, "|", 1e-8, "|", 1e-9, "|", 1e-10, "|", 1e-15, "|", 1e-16, "|", 1e-20, "|", 1.2345678901234567e-7, "|", 1.2345678901234567e-8, "|", 1.2345678901234567e-10, "|", 1.2345678901234567e-20, "|", 5e-324);
   Print("PROBE:mid:", 123.0, "|", 1000000.0, "|", 10000000.0, "|", 100000000.0, "|", 1.5e16, "|", 1.5e19, "|", 1.5e20);

   // --- DoubleToString rounding and precision limits ---
   WS("dts.tie_1.25_-1", DoubleToString(1.25, -1));
   WS("dts.tie_1.35_-1", DoubleToString(1.35, -1));
   WS("dts.tie_1.005_-2", DoubleToString(1.005, -2));
   WS("dts.tie_2.675_-2", DoubleToString(2.675, -2));
   WS("dts.tie_0.5_-1", DoubleToString(0.5, -1));
   WS("dts.tie_-0.5_-1", DoubleToString(-0.5, -1));
   WS("dts.prec_12345678901234567_16", DoubleToString(1.2345678901234567, 16));
   WS("dts.prec_12345678901234567_17", DoubleToString(1.2345678901234567, 17));
   WS("dts.prec_12345678901234567_20", DoubleToString(1.2345678901234567, 20));
   WS("dts.prec_12345678901234567_-16", DoubleToString(1.2345678901234567, -16));
   WS("dts.prec_12345678901234567_-17", DoubleToString(1.2345678901234567, -17));
   WS("dts.prec_12345678901234567_-20", DoubleToString(1.2345678901234567, -20));

   // --- NormalizeDouble rounding/edge behavior ---
   WD("norm.v_0.000000005_8", NormalizeDouble(0.000000005, 8));
   WD("norm.v_1.234567895_8", NormalizeDouble(1.234567895, 8));
   WD("norm.v_1.234567894999_8", NormalizeDouble(1.234567894999, 8));
   WD("norm.v_1.234567895001_8", NormalizeDouble(1.234567895001, 8));
   WD("norm.v_1.500000000_0", NormalizeDouble(1.500000000, 0));
   WD("norm.v_0.5_0", NormalizeDouble(0.5, 0));
   WD("norm.v_-0.5_0", NormalizeDouble(-0.5, 0));
   WD("norm.v_1.5_0", NormalizeDouble(1.5, 0));
   WD("norm.v_-1.5_0", NormalizeDouble(-1.5, 0));
   WD("norm.v_2.5_0", NormalizeDouble(2.5, 0));
   WD("norm.v_-0.0_2", NormalizeDouble(-0.0, 2));
   WD("norm.v_1e20_2", NormalizeDouble(1e20, 2));
   WD("norm.v_123456789012345.67_2", NormalizeDouble(123456789012345.67, 2));
   WD("norm.v_1.23456789_-1", NormalizeDouble(1.23456789, -1));
   WD("norm.v_1.23456789_-2", NormalizeDouble(1.23456789, -2));
   WD("norm.v_1.23456789_9", NormalizeDouble(1.23456789, 9));
   WD("norm.v_1.23456789_15", NormalizeDouble(1.23456789, 15));

   // --- String conversions ---
   WI("sti.neg_overflow", StringToInteger("-9223372036854775809"));
   WI("sti.spaces", StringToInteger("  +42xyz"));
   WI("sti.only_spaces", StringToInteger("   "));
   WD("std.neg_hex", StringToDouble("-0x10"));
   WD("std.upper_hex", StringToDouble("0X1A"));
   WD("std.hex_prefix", StringToDouble("0x"));
   WD("std.hex_tail", StringToDouble("0x1Axyz"));
   WD("std.nan_tail", StringToDouble("nanabc"));
   WD("std.neg_nan", StringToDouble("-nan"));
   WD("std.plus_inf", StringToDouble("+inf"));
   WD("std.infinity", StringToDouble("Infinity"));
   WD("std.big_exp", StringToDouble("1e309"));
   WD("std.neg_big_exp", StringToDouble("-1e309"));
   WD("std.blank", StringToDouble("  "));

   // --- StringToColor / named colors ---
   WS("col.0x10", ShowColor(StringToColor("0x10")));
   WS("col.0x00000010", ShowColor(StringToColor("0x00000010")));
   WS("col.0x00FF2010", ShowColor(StringToColor("0x00FF2010")));
   WS("col.0x000000FF", ShowColor(StringToColor("0x000000FF")));
   WS("col.hex_comma", ShowColor(StringToColor("0x10,0x20,0xFF")));
   WS("col.hash", ShowColor(StringToColor("#00FF2010")));
   WS("col.rgb_spaces", ShowColor(StringToColor(" 16 , 32 , 255 ")));
   WS("col.rgb_space_sep", ShowColor(StringToColor("255 0 0")));
   WS("col.rgb_single", ShowColor(StringToColor("16719888")));
   WS("col.named_dodger", ShowColor(StringToColor("clrDodgerBlue")));
   WS("col.named_unknown", ShowColor(StringToColor("clrNope")));
   WS("col.named_empty", ShowColor(StringToColor("")));
   WS("col.cast_16_32_255", ShowColor(StringToColor("16,32,255")));

   // Named color constants: value and ColorToString(name) round trip.
   WS("named.AliceBlue", ShowColor(clrAliceBlue));
   WS("named.AntiqueWhite", ShowColor(clrAntiqueWhite));
   WS("named.Aqua", ShowColor(clrAqua));
   WS("named.Aquamarine", ShowColor(clrAquamarine));
   WS("named.Azure", ShowColor(clrAzure));
   WS("named.Beige", ShowColor(clrBeige));
   WS("named.Bisque", ShowColor(clrBisque));
   WS("named.Black", ShowColor(clrBlack));
   WS("named.BlanchedAlmond", ShowColor(clrBlanchedAlmond));
   WS("named.Blue", ShowColor(clrBlue));
   WS("named.BlueViolet", ShowColor(clrBlueViolet));
   WS("named.Brown", ShowColor(clrBrown));
   WS("named.BurlyWood", ShowColor(clrBurlyWood));
   WS("named.CadetBlue", ShowColor(clrCadetBlue));
   WS("named.Chartreuse", ShowColor(clrChartreuse));
   WS("named.Chocolate", ShowColor(clrChocolate));
   WS("named.Coral", ShowColor(clrCoral));
   WS("named.CornflowerBlue", ShowColor(clrCornflowerBlue));
   WS("named.Cornsilk", ShowColor(clrCornsilk));
   WS("named.Crimson", ShowColor(clrCrimson));
   WS("named.Cyan", ShowColor(clrCyan));
   WS("named.DarkBlue", ShowColor(clrDarkBlue));
   WS("named.DarkCyan", ShowColor(clrDarkCyan));
   WS("named.DarkGoldenrod", ShowColor(clrDarkGoldenrod));
   WS("named.DarkGray", ShowColor(clrDarkGray));
   WS("named.DarkGreen", ShowColor(clrDarkGreen));
   WS("named.DarkKhaki", ShowColor(clrDarkKhaki));
   WS("named.DarkMagenta", ShowColor(clrDarkMagenta));
   WS("named.DarkOliveGreen", ShowColor(clrDarkOliveGreen));
   WS("named.DarkOrange", ShowColor(clrDarkOrange));
   WS("named.DarkOrchid", ShowColor(clrDarkOrchid));
   WS("named.DarkRed", ShowColor(clrDarkRed));
   WS("named.DarkSalmon", ShowColor(clrDarkSalmon));
   WS("named.DarkSeaGreen", ShowColor(clrDarkSeaGreen));
   WS("named.DarkSlateBlue", ShowColor(clrDarkSlateBlue));
   WS("named.DarkSlateGray", ShowColor(clrDarkSlateGray));
   WS("named.DarkTurquoise", ShowColor(clrDarkTurquoise));
   WS("named.DarkViolet", ShowColor(clrDarkViolet));
   WS("named.DeepPink", ShowColor(clrDeepPink));
   WS("named.DeepSkyBlue", ShowColor(clrDeepSkyBlue));
   WS("named.DimGray", ShowColor(clrDimGray));
   WS("named.DodgerBlue", ShowColor(clrDodgerBlue));
   WS("named.FireBrick", ShowColor(clrFireBrick));
   WS("named.FloralWhite", ShowColor(clrFloralWhite));
   WS("named.ForestGreen", ShowColor(clrForestGreen));
   WS("named.Fuchsia", ShowColor(clrFuchsia));
   WS("named.Gainsboro", ShowColor(clrGainsboro));
   WS("named.GhostWhite", ShowColor(clrGhostWhite));
   WS("named.Gold", ShowColor(clrGold));
   WS("named.Goldenrod", ShowColor(clrGoldenrod));
   WS("named.Gray", ShowColor(clrGray));
   WS("named.Green", ShowColor(clrGreen));
   WS("named.GreenYellow", ShowColor(clrGreenYellow));
   WS("named.Honeydew", ShowColor(clrHoneydew));
   WS("named.HotPink", ShowColor(clrHotPink));
   WS("named.IndianRed", ShowColor(clrIndianRed));
   WS("named.Indigo", ShowColor(clrIndigo));
   WS("named.Ivory", ShowColor(clrIvory));
   WS("named.Khaki", ShowColor(clrKhaki));
   WS("named.Lavender", ShowColor(clrLavender));
   WS("named.LavenderBlush", ShowColor(clrLavenderBlush));
   WS("named.LawnGreen", ShowColor(clrLawnGreen));
   WS("named.LemonChiffon", ShowColor(clrLemonChiffon));
   WS("named.LightBlue", ShowColor(clrLightBlue));
   WS("named.LightCoral", ShowColor(clrLightCoral));
   WS("named.LightCyan", ShowColor(clrLightCyan));
   WS("named.LightGoldenrod", ShowColor(clrLightGoldenrod));
   WS("named.LightGray", ShowColor(clrLightGray));
   WS("named.LightGreen", ShowColor(clrLightGreen));
   WS("named.LightPink", ShowColor(clrLightPink));
   WS("named.LightSalmon", ShowColor(clrLightSalmon));
   WS("named.LightSeaGreen", ShowColor(clrLightSeaGreen));
   WS("named.LightSkyBlue", ShowColor(clrLightSkyBlue));
   WS("named.LightSlateGray", ShowColor(clrLightSlateGray));
   WS("named.LightSteelBlue", ShowColor(clrLightSteelBlue));
   WS("named.LightYellow", ShowColor(clrLightYellow));
   WS("named.Lime", ShowColor(clrLime));
   WS("named.LimeGreen", ShowColor(clrLimeGreen));
   WS("named.Linen", ShowColor(clrLinen));
   WS("named.Magenta", ShowColor(clrMagenta));
   WS("named.Maroon", ShowColor(clrMaroon));
   WS("named.MediumAquamarine", ShowColor(clrMediumAquamarine));
   WS("named.MediumBlue", ShowColor(clrMediumBlue));
   WS("named.MediumOrchid", ShowColor(clrMediumOrchid));
   WS("named.MediumPurple", ShowColor(clrMediumPurple));
   WS("named.MediumSeaGreen", ShowColor(clrMediumSeaGreen));
   WS("named.MediumSlateBlue", ShowColor(clrMediumSlateBlue));
   WS("named.MediumSpringGreen", ShowColor(clrMediumSpringGreen));
   WS("named.MediumTurquoise", ShowColor(clrMediumTurquoise));
   WS("named.MediumVioletRed", ShowColor(clrMediumVioletRed));
   WS("named.MidnightBlue", ShowColor(clrMidnightBlue));
   WS("named.MintCream", ShowColor(clrMintCream));
   WS("named.MistyRose", ShowColor(clrMistyRose));
   WS("named.Moccasin", ShowColor(clrMoccasin));
   WS("named.NavajoWhite", ShowColor(clrNavajoWhite));
   WS("named.Navy", ShowColor(clrNavy));
   WS("named.OldLace", ShowColor(clrOldLace));
   WS("named.Olive", ShowColor(clrOlive));
   WS("named.OliveDrab", ShowColor(clrOliveDrab));
   WS("named.Orange", ShowColor(clrOrange));
   WS("named.OrangeRed", ShowColor(clrOrangeRed));
   WS("named.Orchid", ShowColor(clrOrchid));
   WS("named.PaleGoldenrod", ShowColor(clrPaleGoldenrod));
   WS("named.PaleGreen", ShowColor(clrPaleGreen));
   WS("named.PaleTurquoise", ShowColor(clrPaleTurquoise));
   WS("named.PaleVioletRed", ShowColor(clrPaleVioletRed));
   WS("named.PapayaWhip", ShowColor(clrPapayaWhip));
   WS("named.PeachPuff", ShowColor(clrPeachPuff));
   WS("named.Peru", ShowColor(clrPeru));
   WS("named.Pink", ShowColor(clrPink));
   WS("named.Plum", ShowColor(clrPlum));
   WS("named.PowderBlue", ShowColor(clrPowderBlue));
   WS("named.Purple", ShowColor(clrPurple));
   WS("named.Red", ShowColor(clrRed));
   WS("named.RosyBrown", ShowColor(clrRosyBrown));
   WS("named.RoyalBlue", ShowColor(clrRoyalBlue));
   WS("named.SaddleBrown", ShowColor(clrSaddleBrown));
   WS("named.Salmon", ShowColor(clrSalmon));
   WS("named.SandyBrown", ShowColor(clrSandyBrown));
   WS("named.SeaGreen", ShowColor(clrSeaGreen));
   WS("named.Seashell", ShowColor(clrSeashell));
   WS("named.Sienna", ShowColor(clrSienna));
   WS("named.Silver", ShowColor(clrSilver));
   WS("named.SkyBlue", ShowColor(clrSkyBlue));
   WS("named.SlateBlue", ShowColor(clrSlateBlue));
   WS("named.SlateGray", ShowColor(clrSlateGray));
   WS("named.Snow", ShowColor(clrSnow));
   WS("named.SpringGreen", ShowColor(clrSpringGreen));
   WS("named.SteelBlue", ShowColor(clrSteelBlue));
   WS("named.Tan", ShowColor(clrTan));
   WS("named.Teal", ShowColor(clrTeal));
   WS("named.Thistle", ShowColor(clrThistle));
   WS("named.Tomato", ShowColor(clrTomato));
   WS("named.Turquoise", ShowColor(clrTurquoise));
   WS("named.Violet", ShowColor(clrViolet));
   WS("named.Wheat", ShowColor(clrWheat));
   WS("named.White", ShowColor(clrWhite));
   WS("named.WhiteSmoke", ShowColor(clrWhiteSmoke));
   WS("named.Yellow", ShowColor(clrYellow));
   WS("named.YellowGreen", ShowColor(clrYellowGreen));

   // --- Array fixed vs dynamic ---
   double fixed3[3] = {1, 2, 3};
   double dyn[] = {4, 5, 6, 7};
   WS("array.fixed.is_dynamic", ArrayIsDynamic(fixed3) ? "true" : "false");
   WS("array.dyn.is_dynamic", ArrayIsDynamic(dyn) ? "true" : "false");
   int resize_fixed = ArrayResize(fixed3, 5);
   WI("array.resize_fixed.result", resize_fixed);
   WI("array.resize_fixed.last_error", GetLastError());
   WI("array.resize_fixed.size", ArraySize(fixed3));
   ResetLastError();
   int resize_neg = ArrayResize(dyn, -1);
   WI("array.resize_neg.result", resize_neg);
   WI("array.resize_neg.last_error", GetLastError());
   WI("array.resize_neg.size", ArraySize(dyn));
   ResetLastError();
   ArraySetAsSeries(fixed3, true);
   WS("array.series.fixed_is_dynamic", ArrayIsDynamic(fixed3) ? "true" : "false");
   WI("array.series.fixed0", (long)fixed3[0]);
   ArraySetAsSeries(fixed3, false);
   double static4[4] = {8, 9, 10, 11};
   double dyn2[2];
   ArrayInitialize(dyn2, 0);
   int c_static_dyn = ArrayCopy(dyn2, static4);
   WI("array.copy_dyn2.count", c_static_dyn);
   WI("array.copy_dyn2.size", ArraySize(dyn2));
   WS("array.copy_dyn2.vals", DumpArray(dyn2));
   WI("array.dyn2.is_dynamic", ArrayIsDynamic(dyn2) ? 1 : 0);

   // --- Time parsing partial forms ---
   WI("strtotime.hour_only", (long)StringToTime("2026.12.23 11"));
   WI("strtotime.month_only", (long)StringToTime("2026.12"));
   WI("strtotime.time_only", (long)StringToTime("11:30"));
   WI("strtotime.dotted_time", (long)StringToTime("11:30:59"));
   WI("strtotime.invalid_month", (long)StringToTime("2026.13.40"));
   WI("strtotime.invalid_hour", (long)StringToTime("2026.12.23 25:00:00"));
   WI("strtotime.mixed_sep", (long)StringToTime("2026.12-23 11:30"));
   WI("strtotime.dmy", (long)StringToTime("23.12.2026"));
   WI("strtotime.yearmonthday", (long)StringToTime("20261223"));
   WI("strtotime.yearmonthday_time", (long)StringToTime("20261223 113059"));

   // --- Misc math ---
   double z = StringToDouble("0.0");
   double m = 5.0;
   WD("mathmod.5_0", MathMod(m, z));
   Print("PROBE:math:", MathMod(m, z), "|", MathIsValidNumber(MathSqrt(-1.0)), "|", MathIsValidNumber(1.0 / z));

   FileClose(g_file);
   Print("PROBE:done");
}
