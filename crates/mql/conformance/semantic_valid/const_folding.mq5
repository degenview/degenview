// Original semantic conformance script: enums, constants and constant folding.
#property script_show_inputs

enum SizeChoice
{
   SIZE_SMALL = 1,
   SIZE_MEDIUM,
   SIZE_LARGE = SIZE_MEDIUM * 3
};

const int Count = 4;

int Table[SIZE_LARGE];

void OnStart()
{
   int x = 1 + 2 * 3;
   int y = Count * 2;
   double z = 1.0 / 2.0;
   int arr[4];
   arr[0] = x + y;
   Print(x, " ", y, " ", DoubleToString(z, 2), " ", arr[0], " ", Table[0]);
}
