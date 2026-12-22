__attribute__((visibility("hidden"))) int allowed(int user);
static int calls;

int allowed(int user)
{
  return user == 0;
}

int count(void)
{
  return calls;
}
