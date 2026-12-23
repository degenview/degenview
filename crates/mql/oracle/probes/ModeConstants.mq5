int g_file;
void W(const string n, const long v){ FileWriteString(g_file, n+"="+IntegerToString(v)+"\r\n"); }
void OnStart()
{
  g_file=FileOpen("numeric_probe.txt", FILE_WRITE|FILE_TXT|FILE_ANSI);
  W("MODE_OPEN", MODE_OPEN); W("MODE_LOW", MODE_LOW); W("MODE_HIGH", MODE_HIGH); W("MODE_CLOSE", MODE_CLOSE);
  W("MODE_VOLUME", MODE_VOLUME); W("MODE_REAL_VOLUME", MODE_REAL_VOLUME); W("MODE_SPREAD", MODE_SPREAD);
  FileClose(g_file); Print("PROBE:done");
}
