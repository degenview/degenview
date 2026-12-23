// Original conformance script: valid classes, structs, enums, namespaces and templates.
#property script_show_inputs

class Shape
{
protected:
   int m_width;
   string m_name;
public:
   Shape(string name, int width)
   {
      m_name = name;
      m_width = width;
   }
   virtual ~Shape() {}
   virtual int area() const { return(m_width); }
   string name() const { return(m_name); }
   int operator+(int other) const { return(area() + other); }
};

class Rectangle : public Shape
{
private:
   int m_height;
public:
   Rectangle(int width, int height) : Shape("rect", width), m_height(height) {}
   ~Rectangle() override {}
   int area() const override { return(m_width * m_height); }
   void set_height(int height) { m_height = height; }
};

template <typename T>
T MaxValue(T a, T b)
{
   if(a > b)
      return(a);
   return(b);
}

namespace MathTools
{
   const double Factor = 2.0;
   double Scale(double value)
   {
      return(value * Factor);
   }
}

typedef int (*IntFn)(int);

int Twice(int value)
{
   return(value * 2);
}

int Apply(IntFn fn, int value)
{
   return(fn(value));
}

void OnStart()
{
   Shape *shape = new Rectangle(3, 4);
   int a = shape.area();
   delete shape;
   Rectangle *rect = new Rectangle(2, 5);
   rect.set_height(6);
   int b = rect.area();
   delete rect;
   int c = MaxValue<int>(a + b, 10);
   IntFn fn = Twice;
   int d = Apply(fn, c);
   double e = MathTools::Scale(d);
   Print(a, " ", b, " ", c, " ", d, " ", DoubleToString(e, 2));
}
