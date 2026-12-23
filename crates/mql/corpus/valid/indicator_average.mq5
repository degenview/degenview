// Original corpus script: a synthetic moving-average indicator using MQL5 syntax.
#property indicator_chart_window
#property indicator_buffers 2
#property indicator_plots 2
#property indicator_type1 DRAW_LINE
#property indicator_color1 clrYellow, clrAqua
#property indicator_width1 1
#property indicator_style1 STYLE_SOLID
#property indicator_label1 "Average;Signal"
#property indicator_level1 50.0
#property indicator_levelcolor clrGray
#property indicator_levelstyle STYLE_DOT
#property description "Corpus: moving average style indicator"

input int Period = 14; // Smoothing period
input int Shift = 0; // Horizontal shift in bars
input color LineColor = C'255,200,0';
input datetime StartTime = D'2020.01.01 00:00:00';

double AverageBuffer[];
double SignalBuffer[];

double g_running = 0.0;
long g_calls = 0;

double MeanPrice(const double &open[], const double &high[], const double &low[], const double &close[], int index)
{
    return (open[index] + high[index] + low[index] + close[index]) / 4.0;
}

int OnInit()
{
    SetIndexBuffer(0, AverageBuffer, INDICATOR_DATA);
    SetIndexBuffer(1, SignalBuffer, INDICATOR_DATA);
    PlotIndexSetInteger(0, PLOT_LINE_COLOR, LineColor);
    PlotIndexSetInteger(0, PLOT_DRAW_BEGIN, Period);
    PlotIndexSetInteger(0, PLOT_SHIFT, Shift);
    PlotIndexSetDouble(0, PLOT_EMPTY_VALUE, EMPTY_VALUE);
    IndicatorSetString(INDICATOR_SHORTNAME, "Corpus Average(" + IntegerToString(Period) + ")");
    IndicatorSetInteger(INDICATOR_DIGITS, Digits());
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
    if(rates_total <= Period)
        return(0);
    int start = prev_calculated > 0 ? prev_calculated - 1 : Period;
    for(int i = start; i < rates_total; i++)
    {
        double sum = 0.0;
        for(int k = 0; k < Period; k++)
        {
            int idx = i - k;
            if(time[idx] < StartTime)
            {
                AverageBuffer[i] = EMPTY_VALUE;
                continue;
            }
            sum += MeanPrice(open, high, low, close, idx);
        }
        AverageBuffer[i] = sum / Period;
        if(i > 0)
            SignalBuffer[i] = (AverageBuffer[i] + AverageBuffer[i - 1]) / 2.0;
        else
            SignalBuffer[i] = AverageBuffer[i];
    }
    g_running = AverageBuffer[rates_total - 1];
    g_calls++;
    return(rates_total);
}
