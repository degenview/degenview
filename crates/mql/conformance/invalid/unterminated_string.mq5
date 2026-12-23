// Invalid: unterminated string literal.
void OnStart()
{
   string text = "unterminated;
   Print(text);
}
