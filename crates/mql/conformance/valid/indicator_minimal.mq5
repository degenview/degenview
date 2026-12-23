// Original conformance script: a complete indicator.
#property indicator_chart_window
#property indicator_buffers 2
#property indicator_plots 2
#property indicator_type1 DRAW_LINE
#property indicator_color1 clrDodgerBlue, clrTomato
#property indicator_width1 2
#property indicator_label1 "Fast;Slow"
#property indicator_minimum 0
#property indicator_maximum 100
#property version "1.00"
#property description "Conformance indicator"

input int InpPeriod = 8;
input double InpScale = 1.0;

double FastBuffer[];
double SlowBuffer[];

int OnInit()
{
   SetIndexBuffer(0, FastBuffer, INDICATOR_DATA);
   SetIndexBuffer(1, SlowBuffer, INDICATOR_DATA);
   PlotIndexSetInteger(0, PLOT_DRAW_BEGIN, InpPeriod);
   IndicatorSetString(INDICATOR_SHORTNAME, "Conformance " + IntegerToString(InpPeriod));
   return(INIT_SUCCEEDED);
}

void OnDeinit(const int reason)
{
   Print("deinit ", reason);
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
   if(rates_total < InpPeriod)
      return(0);
   int start = prev_calculated > 1 ? prev_calculated - 1 : 0;
   for(int i = start; i < rates_total && !IsStopped(); i++)
   {
      FastBuffer[i] = close[i] * InpScale;
      SlowBuffer[i] = (open[i] + high[i] + low[i] + close[i]) / 4.0;
   }
   return(rates_total);
}
