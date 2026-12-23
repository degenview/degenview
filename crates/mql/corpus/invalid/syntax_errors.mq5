// Original corpus script: syntax-error recovery (not part of the valid corpus).
int Good() { return 1; }

int MissingBody(int value
{
    int x = value;
    return x;
}

void Broken()
{
    int a = ;
    double b = 1.0 + ;
    if(a > 0)
        Print("x"
    else
        Print("y");
}

int AlsoGood() { return 2; }
