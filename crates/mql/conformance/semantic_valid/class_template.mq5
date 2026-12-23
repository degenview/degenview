template <typename T>
class Box
{
public:
   T value;
};

Box<int> box;

void OnStart()
{
   Print(box.value);
}
