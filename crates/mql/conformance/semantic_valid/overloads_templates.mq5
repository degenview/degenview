// Original semantic conformance script: overloads, templates and function pointers.
#property script_show_inputs

template <typename T>
T MaxOf(T a, T b)
{
   if(a > b)
      return(a);
   return(b);
}

int Combine(int a, int b)
{
   return(a + b);
}

double Combine(double a, double b)
{
   return(a + b);
}

string Combine(string a, string b)
{
   return(a + b);
}

typedef int (*IntBinary)(int a, int b);

int Apply(IntBinary fn, int a, int b)
{
   return(fn(a, b));
}

void OnStart()
{
   int a = MaxOf<int>(3, 5);
   double b = MaxOf<double>(1.5, 2.5);
   int c = Combine(1, 2);
   double d = Combine(1.5, 2.5);
   string e = Combine("a", "b");
   IntBinary fn = Combine;
   int f = Apply(fn, 3, 4);
   Print(a, " ", b, " ", c, " ", d, " ", e, " ", f);
}
