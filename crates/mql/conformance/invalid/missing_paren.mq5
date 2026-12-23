// Invalid: parameter list is missing a closing parenthesis.
void Helper(int value
{
   Print(value);
}

void OnStart()
{
   Helper(1);
}
