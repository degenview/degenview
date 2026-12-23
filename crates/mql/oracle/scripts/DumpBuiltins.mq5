// Original Stage 4 oracle script: dump bars and built-in indicator handle buffers for EURUSD H1.
int GetBuf(const int handle, const int buffer, const int count, double &out[])
{
   int n = 0;
   for(int tries = 0; tries < 100; tries++)
   {
      n = CopyBuffer(handle, buffer, 1, count, out);
      if(n == count)
         break;
      Sleep(100);
   }
   return n;
}

void OnStart()
{
   string symbol = "EURUSD";
   ENUM_TIMEFRAMES tf = PERIOD_H1;
   int count = 200;
   int h_ma_sma = iMA(symbol, tf, 14, 0, MODE_SMA, PRICE_CLOSE);
   int h_ma_ema = iMA(symbol, tf, 14, 0, MODE_EMA, PRICE_CLOSE);
   int h_ma_smma = iMA(symbol, tf, 14, 0, MODE_SMMA, PRICE_CLOSE);
   int h_ma_lwma = iMA(symbol, tf, 14, 0, MODE_LWMA, PRICE_CLOSE);
   int h_rsi = iRSI(symbol, tf, 14, PRICE_CLOSE);
   int h_atr = iATR(symbol, tf, 14);
   int h_std = iStdDev(symbol, tf, 20, 0, MODE_SMA, PRICE_CLOSE);
   int h_mom = iMomentum(symbol, tf, 14, PRICE_CLOSE);
   int h_cci = iCCI(symbol, tf, 14, PRICE_TYPICAL);
   int h_bands = iBands(symbol, tf, 20, 0, 2.0, PRICE_CLOSE);
   int h_macd = iMACD(symbol, tf, 12, 26, 9, PRICE_CLOSE);
   int h_stoch = iStochastic(symbol, tf, 5, 3, 3, MODE_SMA, 0);
   int h_adx = iADX(symbol, tf, 14);
   int h_obv = iOBV(symbol, tf, 0);
   int h_vol = iVolumes(symbol, tf, 0);
   int h_sar = iSAR(symbol, tf, 0.02, 0.2);
   MqlRates rates[];
   int nr = CopyRates(symbol, tf, 1, count, rates);
   double ma_sma[], ma_ema[], ma_smma[], ma_lwma[], rsi[], atr[], stdv[], mom[], cci[], bands_mid[], bands_up[], bands_lo[], macd_main[], macd_sig[], stoch_main[], stoch_sig[], adx_main[], adx_plus[], adx_minus[], obv[], vol[], sar[];
   int n_ma_sma = GetBuf(h_ma_sma, 0, count, ma_sma);
   int n_ma_ema = GetBuf(h_ma_ema, 0, count, ma_ema);
   int n_ma_smma = GetBuf(h_ma_smma, 0, count, ma_smma);
   int n_ma_lwma = GetBuf(h_ma_lwma, 0, count, ma_lwma);
   int n_rsi = GetBuf(h_rsi, 0, count, rsi);
   int n_atr = GetBuf(h_atr, 0, count, atr);
   int n_std = GetBuf(h_std, 0, count, stdv);
   int n_mom = GetBuf(h_mom, 0, count, mom);
   int n_cci = GetBuf(h_cci, 0, count, cci);
   int n_bands = GetBuf(h_bands, 0, count, bands_mid) == count && GetBuf(h_bands, 1, count, bands_up) == count && GetBuf(h_bands, 2, count, bands_lo) == count ? count : 0;
   int n_macd = GetBuf(h_macd, 0, count, macd_main) == count && GetBuf(h_macd, 1, count, macd_sig) == count ? count : 0;
   int n_stoch = GetBuf(h_stoch, 0, count, stoch_main) == count && GetBuf(h_stoch, 1, count, stoch_sig) == count ? count : 0;
   int n_adx = GetBuf(h_adx, 0, count, adx_main) == count && GetBuf(h_adx, 1, count, adx_plus) == count && GetBuf(h_adx, 2, count, adx_minus) == count ? count : 0;
   int n_obv = GetBuf(h_obv, 0, count, obv);
   int n_vol = GetBuf(h_vol, 0, count, vol);
   int n_sar = GetBuf(h_sar, 0, count, sar);
   int f = FileOpen("builtin_case.csv", FILE_WRITE | FILE_TXT | FILE_ANSI);
   if(f == INVALID_HANDLE) { Print("open failed ", GetLastError()); return; }
   FileWriteString(f, "bars=" + IntegerToString(nr) + " ma=" + IntegerToString(n_ma_sma) + "," + IntegerToString(n_ma_ema) + "," + IntegerToString(n_ma_smma) + "," + IntegerToString(n_ma_lwma) + " rsi=" + IntegerToString(n_rsi) + " atr=" + IntegerToString(n_atr) + " std=" + IntegerToString(n_std) + " mom=" + IntegerToString(n_mom) + " cci=" + IntegerToString(n_cci) + " bands=" + IntegerToString(n_bands) + " macd=" + IntegerToString(n_macd) + " stoch=" + IntegerToString(n_stoch) + " adx=" + IntegerToString(n_adx) + " obv=" + IntegerToString(n_obv) + " vol=" + IntegerToString(n_vol) + " sar=" + IntegerToString(n_sar) + "\r\n");
   int n = MathMin(nr, count);
   for(int i = 0; i < n; i++)
   {
      string line = IntegerToString(rates[i].time) + "," + DoubleToString(rates[i].open, 8) + "," + DoubleToString(rates[i].high, 8) + "," + DoubleToString(rates[i].low, 8) + "," + DoubleToString(rates[i].close, 8) + "," + IntegerToString(rates[i].tick_volume) + "," + IntegerToString(rates[i].real_volume) + "," + IntegerToString(rates[i].spread);
      line += "," + DoubleToString(ma_sma[i], 8) + "," + DoubleToString(ma_ema[i], 8) + "," + DoubleToString(ma_smma[i], 8) + "," + DoubleToString(ma_lwma[i], 8);
      line += "," + DoubleToString(rsi[i], 8) + "," + DoubleToString(atr[i], 8) + "," + DoubleToString(stdv[i], 8) + "," + DoubleToString(mom[i], 8) + "," + DoubleToString(cci[i], 8);
      line += "," + DoubleToString(bands_mid[i], 8) + "," + DoubleToString(bands_up[i], 8) + "," + DoubleToString(bands_lo[i], 8);
      line += "," + DoubleToString(macd_main[i], 8) + "," + DoubleToString(macd_sig[i], 8);
      line += "," + DoubleToString(stoch_main[i], 8) + "," + DoubleToString(stoch_sig[i], 8);
      line += "," + DoubleToString(adx_main[i], 8) + "," + DoubleToString(adx_plus[i], 8) + "," + DoubleToString(adx_minus[i], 8);
      line += "," + DoubleToString(obv[i], 8) + "," + DoubleToString(vol[i], 8) + "," + DoubleToString(sar[i], 8);
      FileWriteString(f, line + "\r\n");
   }
   FileClose(f);
   Print("builtin dump done");
}
