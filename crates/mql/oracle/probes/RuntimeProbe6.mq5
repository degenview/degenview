// Original MT5 oracle probe 6: fixed string methods, global string built-ins, array Size,
// NormalizeDouble boundary checks and StringToColor signs.
int g_file = INVALID_HANDLE;
void W(const string name, const string value) { FileWriteString(g_file, name + "=" + value + "\r\n"); }
void WD(const string name, const double value) { W(name + ".fix16", DoubleToString(value, 16)); }
void WI(const string name, const long value) { W(name, IntegerToString(value)); }
void WS(const string name, const string value) { W(name, "\"" + value + "\""); }
string ShowColor(const color c) { return ColorToString(c, false) + "/" + ColorToString(c, true); }

void OnStart()
{
   g_file = FileOpen("numeric_probe.txt", FILE_WRITE | FILE_TXT | FILE_ANSI);
   if(g_file == INVALID_HANDLE) { Print("probe file open failed ", GetLastError()); return; }

   // --- String methods ---
   string sm = "  Abcabc  ";
   WI("m.length", sm.Length());
   WS("m.substr23", sm.Substr(2, 3));
   WS("m.substr2neg", sm.Substr(2, -1));
   WS("m.substr_far", sm.Substr(100, 2));
   WI("m.find_bc", sm.Find("bc"));
   WI("m.find_bc4", sm.Find("bc", 4));
   WI("m.find_zz", sm.Find("zz"));

   string smr = "abcabc";
   int rc = smr.Replace("bc", "X");
   WI("m.replace.count", rc);
   WS("m.replace.after", smr);
   string sml = "  Abc  ";
   int tl = sml.TrimLeft();
   WI("m.trimleft.count", tl);
   WS("m.trimleft.after", sml);
   string smr2 = "  Abc  ";
   int tr = smr2.TrimRight();
   WI("m.trimright.count", tr);
   WS("m.trimright.after", smr2);

   string smi = "hello";
   bool binit = smi.Init(3, 'x');
   WS("m.init.ret", binit ? "true" : "false");
   WS("m.init.after", smi);
   string smf = "hello";
   bool bfill = smf.Fill('y');
   WS("m.fill.ret", bfill ? "true" : "false");
   WS("m.fill.after", smf);
   string smres = "hi";
   bool bres = smres.Reserve(10);
   WS("m.reserve.ret", bres ? "true" : "false");
   WS("m.reserve.after", smres);

   WI("m.compare_eq", sm.Compare("  Abcabc  "));
   WI("m.compare_lt", sm.Compare("  Abcabd  "));
   WI("m.compare_gt", sm.Compare("  Abcab  "));
   WI("m.compare_case", "Abc".Compare("abc"));
   WI("m.compare_nocase", "Abc".Compare("abc", false));

   string split_src = "a,b,,c";
   string parts[];
   int pc = split_src.Split(',', parts);
   WI("m.split.count", pc);
   WI("m.split.size", ArraySize(parts));
   WS("m.split.0", parts[0]);
   WS("m.split.1", parts[1]);
   WS("m.split.2", parts[2]);
   WS("m.split.3", parts[3]);
   string s2 = "a-b-c";
   string parts2[];
   int pc2 = s2.Split('-', parts2);
   WI("m.split2.count", pc2);
   string s3 = "abc";
   string parts3[];
   int pc3 = s3.Split((ushort)0, parts3);
   WI("m.split3.count", pc3);
   WS("m.split3.0", parts3[0]);

   // --- Global string built-ins ---
   string g1 = "  Abc  ";
   int gtl = StringTrimLeft(g1);
   WI("g.trimleft.count", gtl);
   WS("g.trimleft.after", g1);
   string g2 = "  Abc  ";
   int gtr = StringTrimRight(g2);
   WI("g.trimright.count", gtr);
   WS("g.trimright.after", g2);

   string fill = "hello";
   bool bfillg = StringFill(fill, 'y');
   WS("g.fill3.ret", bfillg ? "true" : "false");
   WS("g.fill3.after", fill);
   string fill2 = "hello";
   bool bfillg2 = StringFill(fill2, 'z');
   WS("g.fill10.ret", bfillg2 ? "true" : "false");
   WS("g.fill10.after", fill2);
   string ini = "hello";
   bool bi = StringInit(ini, 3, 'x');
   WS("g.init.ret", bi ? "true" : "false");
   WS("g.init.after", ini);
   string ini2 = "hello";
   bool bi2 = StringInit(ini2, 4);
   WS("g.init4.ret", bi2 ? "true" : "false");
   WS("g.init4.after", ini2);
   string res = "hi";
   bool bresg = StringReserve(res, 10);
   WS("g.reserve.ret", bresg ? "true" : "false");
   WS("g.reserve.after", res);

   string lower = "AbC123";
   bool blo = StringToLower(lower);
   WS("g.lower.ret", blo ? "true" : "false");
   WS("g.lower.after", lower);
   string upper = "AbC123";
   bool bup = StringToUpper(upper);
   WS("g.upper.ret", bup ? "true" : "false");
   WS("g.upper.after", upper);

   WI("g.compare_cs_eq", StringCompare("Abc", "abc"));
   WI("g.compare_ci_eq", StringCompare("Abc", "abc", false));
   WI("g.compare_lt", StringCompare("abc", "abd"));
   WI("g.compare_gt", StringCompare("abd", "abc"));

   string setc = "abc";
   int sc = StringSetCharacter(setc, 1, 'Z');
   WI("g.setchar.ret", sc);
   WS("g.setchar.after", setc);
   int gc = StringGetCharacter(setc, 1);
   WI("g.getchar", gc);
   WI("g.bufferlen_ascii", StringBufferLen("abc"));
   string uni = ShortToString(945) + ShortToString(946);
   WI("g.bufferlen_uni", StringBufferLen(uni));
   WI("g.len_uni", StringLen(uni));
   string uni2 = "abc";
   StringSetCharacter(uni2, 0, 945);
   WI("g.setchar_uni_ret", StringGetCharacter(uni2, 0));
   WI("g.setchar_uni_len", StringLen(uni2));

   // --- Array Size method ---
   int arr[] = {1, 2, 3, 4};
   WI("arr.size_method", arr.Size());
   double fixed4[3] = {1, 2, 3};
   WI("arr.fixed_size_method", fixed4.Size());

   // --- NormalizeDouble boundary checks ---
   double low = StringToDouble("1.0049999999999999");
   double high = StringToDouble("1.0050000000000001");
   WD("nd.low", low);
   WD("nd.high", high);
   WD("nd.low_2", NormalizeDouble(low, 2));
   WD("nd.high_2", NormalizeDouble(high, 2));
   double probes[] = {0.004, 0.0049, 0.00499, 0.004999, 0.0049999, 0.00499999, 0.004999999, 0.005, 0.005000001};
   string pnames[] = {"0.004", "0.0049", "0.00499", "0.004999", "0.0049999", "0.00499999", "0.004999999", "0.005", "0.005000001"};
   for(int i = 0; i < ArraySize(probes); i++)
   {
      WD("nd.p." + pnames[i], probes[i]);
      WD("nd.p." + pnames[i] + "_2", NormalizeDouble(probes[i], 2));
      WD("nd.p." + pnames[i] + "_x100", probes[i] * 100.0);
   }
   double probes2[] = {1.234999999, 1.23499999, 1.2349999, 1.234999, 1.235, 1.2350001};
   string p2names[] = {"1.234999999", "1.23499999", "1.2349999", "1.234999", "1.235", "1.2350001"};
   for(int i = 0; i < ArraySize(probes2); i++)
   {
      WD("nd.q." + p2names[i], probes2[i]);
      WD("nd.q." + p2names[i] + "_3", NormalizeDouble(probes2[i], 3));
   }
   double parsed = StringToDouble("0.004999999");
   WD("nd.parsed0.004999999", parsed);
   WD("nd.parsed0.004999999_2", NormalizeDouble(parsed, 2));
   WD("nd.parsed_low_2", NormalizeDouble(StringToDouble("1.0049999999999999"), 2));

   // --- StringToColor signs/forms ---
   WS("sc.-2,0,0", ShowColor(StringToColor("-2,0,0")));
   WS("sc.-5,0,0", ShowColor(StringToColor("-5,0,0")));
   WS("sc.-300,0,0", ShowColor(StringToColor("-300,0,0")));
   WS("sc.+5,0,0", ShowColor(StringToColor("+5,0,0")));
   WS("sc.255,-1,0", ShowColor(StringToColor("255,-1,0")));
   WS("sc.0255,0,0", ShowColor(StringToColor("0255,0,0")));
   WS("sc.0X10,0,0", ShowColor(StringToColor("0X10,0,0")));

   FileClose(g_file);
   Print("PROBE:done");
}
