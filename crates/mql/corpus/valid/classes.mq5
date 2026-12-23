// Original corpus script: classes, inheritance, virtual methods, operators and templates.
#property description "Corpus: classes"

class Shape
{
protected:
    string m_name;
    int m_width;
public:
    Shape(string name, int width)
    {
        m_name = name;
        m_width = width;
    }
    virtual ~Shape() {}
    virtual int area() const { return m_width; }
    string name() const { return m_name; }
    void set_width(int width) { m_width = width; }
    int operator+(int other) const { return area() + other; }
};

class Rectangle : public Shape
{
private:
    int m_height;
public:
    Rectangle(int width, int height) : Shape("rectangle", width), m_height(height) {}
    ~Rectangle() override {}
    int area() const override { return m_width * m_height; }
};

template <typename T>
T Clamp(T value, T low, T high)
{
    if(value < low)
        return low;
    if(value > high)
        return high;
    return value;
}

typedef int (*Transform)(int value);

int DoubleIt(int value)
{
    return value * 2;
}

int Apply(Transform fn, int value)
{
    return fn(value);
}

void Classes()
{
    Shape *shape = new Rectangle(3, 4);
    int a = shape.area();
    Shape *plain = new Shape("plain", 5);
    int b = plain.area();
    delete shape;
    delete plain;
    int clamped = Clamp<int>(a + b, 0, 10);
    Transform fn = DoubleIt;
    int doubled = Apply(fn, clamped);
    Rectangle *rect = new Rectangle(2, 2);
    int direct = rect.area() + rect + 1;
    rect.set_width(6);
    delete rect;
    int c = DoubleIt(doubled + direct) + (int)3.9;
    Print(c);
}
