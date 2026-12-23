// Original corpus script: language basics and control flow.
#property description "Corpus: basics"
#property version "1.0"

enum Direction
{
    Up = 1,
    Down = -1,
    Flat = 0,
};

struct Sample
{
    datetime time;
    double value;
};

const double EPSILON = 1e-9;

int Compare(double a, double b)
{
    if(a > b + EPSILON)
        return 1;
    if(a < b - EPSILON)
        return -1;
    return 0;
}

Sample MakeSample(long index, double price)
{
    Sample sample;
    sample.time = D'2026.01.01 00:00:00' + index * 60;
    sample.value = price;
    return sample;
}

int SumArray(int values[], int count)
{
    int total = 0;
    for(int i = 0; i < count; i++)
        total += values[i];
    return total;
}

void Exercise()
{
    int values[] = {3, 1, 4, 1, 5};
    int total = SumArray(values, 5);
    Direction dir = total > 5 ? Up : Flat;
    double ratio = (double)total / 5.0;
    string label = "total=" + IntegerToString(total) + ", ratio=" + DoubleToString(ratio, 2);
    Print(label);
    Sample s = MakeSample(10, ratio);
    switch(dir)
    {
        case Up:
            Print("up ", s.value);
            break;
        case Down:
            Print("down");
            break;
        default:
            Print("other");
            break;
    }
    int i = 0;
    do
    {
        if(i == 2)
        {
            i++;
            continue;
        }
        i++;
    }
    while(i < 4);
    while(i > 0)
    {
        i--;
    }
    (void)Compare(1.0, 2.0);
}
