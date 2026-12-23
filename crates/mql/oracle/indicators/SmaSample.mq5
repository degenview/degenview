// Original Stage 4 oracle indicator: simple moving average of close.
#property indicator_chart_window
#property indicator_buffers 1
#property indicator_plots 1
#property indicator_type1 DRAW_LINE
#property indicator_color1 clrRed
#property indicator_style1 STYLE_SOLID
#property indicator_width1 1
#property indicator_label1 "SMA"
#property description "Original Stage 4 oracle SMA indicator"

input int Length = 14;

double Value[];

int OnInit()
{
   SetIndexBuffer(0, Value, INDICATOR_DATA);
   PlotIndexSetInteger(0, PLOT_DRAW_BEGIN, Length);
   IndicatorSetString(INDICATOR_SHORTNAME, "SMA(" + IntegerToString(Length) + ")");
   return(INIT_SUCCEEDED);
}

int OnCalculate(const int rates_total,
                const int prev_calculated,
                const datetime &time[],
                const double &open[],
                const double &high[],
                const double &low[],
                const double &close[],
                const long &tick_volume[],
                const long &volume[],
                const int &spread[])
{
   if(rates_total < Length)
      return(0);
   int start = prev_calculated > 0 ? prev_calculated - 1 : Length - 1;
   for(int i = start; i < rates_total; i++)
   {
      double sum = 0.0;
      for(int k = 0; k < Length; k++)
         sum += close[i - k];
      Value[i] = sum / Length;
   }
   return(rates_total);
}
