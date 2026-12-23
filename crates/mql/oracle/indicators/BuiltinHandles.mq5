// Original test indicator: exercise Stage 4 built-in indicator handles on host bars.
#property indicator_chart_window
#property indicator_buffers 22
#property indicator_plots 22
double B0[];
double B1[];
double B2[];
double B3[];
double B4[];
double B5[];
double B6[];
double B7[];
double B8[];
double B9[];
double B10[];
double B11[];
double B12[];
double B13[];
double B14[];
double B15[];
double B16[];
double B17[];
double B18[];
double B19[];
double B20[];
double B21[];
void CopyInto(const int handle, const int buffer, const int n, double &dst[])
{
   double tmp[];
   int got = CopyBuffer(handle, buffer, 0, n, tmp);
   for(int i = 0; i < n; i++)
      dst[i] = i < got ? tmp[i] : 0.0;
}
int OnInit()
{
   SetIndexBuffer(0, B0, INDICATOR_CALCULATIONS);
   SetIndexBuffer(1, B1, INDICATOR_CALCULATIONS);
   SetIndexBuffer(2, B2, INDICATOR_CALCULATIONS);
   SetIndexBuffer(3, B3, INDICATOR_CALCULATIONS);
   SetIndexBuffer(4, B4, INDICATOR_CALCULATIONS);
   SetIndexBuffer(5, B5, INDICATOR_CALCULATIONS);
   SetIndexBuffer(6, B6, INDICATOR_CALCULATIONS);
   SetIndexBuffer(7, B7, INDICATOR_CALCULATIONS);
   SetIndexBuffer(8, B8, INDICATOR_CALCULATIONS);
   SetIndexBuffer(9, B9, INDICATOR_CALCULATIONS);
   SetIndexBuffer(10, B10, INDICATOR_CALCULATIONS);
   SetIndexBuffer(11, B11, INDICATOR_CALCULATIONS);
   SetIndexBuffer(12, B12, INDICATOR_CALCULATIONS);
   SetIndexBuffer(13, B13, INDICATOR_CALCULATIONS);
   SetIndexBuffer(14, B14, INDICATOR_CALCULATIONS);
   SetIndexBuffer(15, B15, INDICATOR_CALCULATIONS);
   SetIndexBuffer(16, B16, INDICATOR_CALCULATIONS);
   SetIndexBuffer(17, B17, INDICATOR_CALCULATIONS);
   SetIndexBuffer(18, B18, INDICATOR_CALCULATIONS);
   SetIndexBuffer(19, B19, INDICATOR_CALCULATIONS);
   SetIndexBuffer(20, B20, INDICATOR_CALCULATIONS);
   SetIndexBuffer(21, B21, INDICATOR_CALCULATIONS);
   return INIT_SUCCEEDED;
}
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
   int h0 = iMA(_Symbol, _Period, 14, 0, MODE_SMA, PRICE_CLOSE);
   CopyInto(h0, 0, rates_total, B0);
   int h1 = iMA(_Symbol, _Period, 14, 0, MODE_EMA, PRICE_CLOSE);
   CopyInto(h1, 0, rates_total, B1);
   int h2 = iMA(_Symbol, _Period, 14, 0, MODE_SMMA, PRICE_CLOSE);
   CopyInto(h2, 0, rates_total, B2);
   int h3 = iMA(_Symbol, _Period, 14, 0, MODE_LWMA, PRICE_CLOSE);
   CopyInto(h3, 0, rates_total, B3);
   int h4 = iRSI(_Symbol, _Period, 14, PRICE_CLOSE);
   CopyInto(h4, 0, rates_total, B4);
   int h5 = iATR(_Symbol, _Period, 14);
   CopyInto(h5, 0, rates_total, B5);
   int h6 = iStdDev(_Symbol, _Period, 20, 0, MODE_SMA, PRICE_CLOSE);
   CopyInto(h6, 0, rates_total, B6);
   int h7 = iMomentum(_Symbol, _Period, 14, PRICE_CLOSE);
   CopyInto(h7, 0, rates_total, B7);
   int h8 = iCCI(_Symbol, _Period, 14, PRICE_TYPICAL);
   CopyInto(h8, 0, rates_total, B8);
   int h9 = iOBV(_Symbol, _Period, 0);
   CopyInto(h9, 0, rates_total, B9);
   int h10 = iVolumes(_Symbol, _Period, 0);
   CopyInto(h10, 0, rates_total, B10);
   int h11 = iMACD(_Symbol, _Period, 12, 26, 9, PRICE_CLOSE);
   CopyInto(h11, 0, rates_total, B11);
   CopyInto(h11, 1, rates_total, B12);
   int h12 = iBands(_Symbol, _Period, 20, 0, 2.0, PRICE_CLOSE);
   CopyInto(h12, 0, rates_total, B13);
   CopyInto(h12, 1, rates_total, B14);
   CopyInto(h12, 2, rates_total, B15);
   int h13 = iStochastic(_Symbol, _Period, 5, 3, 3, MODE_SMA, 0);
   CopyInto(h13, 0, rates_total, B16);
   CopyInto(h13, 1, rates_total, B17);
   int h14 = iADX(_Symbol, _Period, 14);
   CopyInto(h14, 0, rates_total, B18);
   CopyInto(h14, 1, rates_total, B19);
   CopyInto(h14, 2, rates_total, B20);
   int h15 = iSAR(_Symbol, _Period, 0.02, 0.2);
   CopyInto(h15, 0, rates_total, B21);
   return rates_total;
}
