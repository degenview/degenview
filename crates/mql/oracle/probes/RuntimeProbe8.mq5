// Original MT5 oracle probe 8: string ordering and StringFormat.
int g_file = INVALID_HANDLE;
void W(const string name, const string value) { FileWriteString(g_file, name + "=" + value + "\r\n"); }
void WI(const string name, const long value) { W(name, IntegerToString(value)); }

void Cmp(const string name, const string a, const string b)
{
   WI(name + ".cs", StringCompare(a, b));
   WI(name + ".ci", StringCompare(a, b, false));
   WI(name + ".mcs", a.Compare(b));
   WI(name + ".mci", a.Compare(b, false));
}

void OnStart()
{
   g_file = FileOpen("numeric_probe.txt", FILE_WRITE | FILE_TXT | FILE_ANSI);
   if(g_file == INVALID_HANDLE) return;
   Cmp("Abc_abc", "Abc", "abc");
   Cmp("abc_Abc", "abc", "Abc");
   Cmp("A_a", "A", "a");
   Cmp("a_A", "a", "A");
   Cmp("B_a", "B", "a");
   Cmp("Z_a", "Z", "a");
   Cmp("Ab_ab", "Ab", "ab");
   Cmp("AB_ab", "AB", "ab");
   Cmp("Abc_abd", "Abc", "abd");
   Cmp("abc_Abd", "abc", "Abd");
   Cmp("empty_a", "", "a");
   Cmp("a_empty", "a", "");
   Cmp("123_A", "123", "A");
   Cmp("same", "x", "x");
   string out = StringFormat("%d|%.2f|%s|%x", 42, 1.235, "hi", 255);
   W("stringformat", out);
   FileClose(g_file);
   Print("PROBE:done");
}
