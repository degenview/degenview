class Secret
{
private:
   int hidden;
public:
   Secret() : hidden(1) {}
};
void OnStart()
{
   Secret s;
   Print(s.hidden);
}
