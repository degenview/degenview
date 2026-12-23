// Original conformance script: function pointers and references.
#property script_show_inputs

typedef double (*PriceFn)(double value, int factor);

double Multiply(double value, int factor)
{
   return(value * factor);
}

double AddOne(double value, int factor)
{
   return(value + factor);
}

void Update(int &target, int value)
{
   target = value;
}

double UseFunction(PriceFn fn, double value, int factor)
{
   return(fn(value, factor));
}

void Collect(double &values[], int count)
{
   for(int i = 0; i < count; i++)
      values[i] = i * 1.5;
}

void OnStart()
{
   PriceFn fn = Multiply;
   double a = UseFunction(fn, 2.0, 3);
   fn = AddOne;
   double b = UseFunction(fn, 2.0, 3);
   int number = 0;
   Update(number, 7);
   double values[3];
   Collect(values, 3);
   Print(a, " ", b, " ", number, " ", values[2]);
}
