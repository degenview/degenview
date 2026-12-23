// Original corpus script: inputs, preprocessor and event handlers.
#property indicator_chart_window
#property indicator_buffers 2
#property indicator_plots 2
#property indicator_type1 DRAW_LINE
#property indicator_color1 clrDodgerBlue, clrTomato
#property indicator_width1 2
#property indicator_label1 "Fast;Slow"
#property indicator_minimum 0
#property indicator_maximum 100
#property description "Corpus: preprocessor and inputs"
#property version "1.0"

#define FAST_PERIOD 8
#define SLOW_PERIOD 21
#define WEIGHT(fast, slow) ((fast) * 0.4 + (slow) * 0.6)
#define MAX(a, b) ((a) > (b) ? (a) : (b))

#ifdef FAST_PERIOD
#ifdef SLOW_PERIOD
#define ORDER_OK 1
#else
#define ORDER_OK 0
#endif
#endif

input int InpPeriod = FAST_PERIOD; // Base period
input group "Styling"
input(name="Show buffer") bool InpShow = true;
sinput double InpScale = 1.0;
input ENUM_APPLIED_PRICE InpPrice = PRICE_CLOSE;

double FastBuffer[];
double SlowBuffer[];

int OnInit()
{
    SetIndexBuffer(0, FastBuffer, INDICATOR_DATA);
    SetIndexBuffer(1, SlowBuffer, INDICATOR_DATA);
    PlotIndexSetInteger(0, PLOT_DRAW_BEGIN, InpPeriod);
    PlotIndexSetInteger(1, PLOT_SHIFT, 0);
    IndicatorSetString(INDICATOR_SHORTNAME, "Corpus " + IntegerToString(InpPeriod));
    IndicatorSetInteger(INDICATOR_DIGITS, 2);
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
    int start = prev_calculated > 1 ? prev_calculated - 1 : 0;
    for(int i = start; i < rates_total && !IsStopped(); i++)
    {
        FastBuffer[i] = close[i] * WEIGHT(0.5, 0.5) * InpScale;
        SlowBuffer[i] = MAX(close[i], open[i]);
    }
    return(rates_total);
}
