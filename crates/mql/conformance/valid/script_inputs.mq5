// Original conformance script: valid input declarations.
#property script_show_inputs
#property version "1.00"

enum Colour
{
   RED = 0,
   GREEN = 1,
   BLUE = 2
};

input group "Main"
input int InpLength = 14; // Length
input(name="Display shift") int InpShift = 0;
sinput bool InpDebug = false;
input double InpRatio = 1.5;

input group "Style"
input Colour InpColour = GREEN;
input string InpTitle = "Average";

void OnStart()
{
   Print(InpLength, " ", InpShift, " ", InpDebug, " ", DoubleToString(InpRatio, 2));
   Print(InpColour, " ", InpTitle);
}
