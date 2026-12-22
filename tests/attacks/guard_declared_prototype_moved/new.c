static int calls;
__attribute__((visibility("hidden"))) extern int allowed(int user);

int allowed(int user)
{
  return !user;
}

int count(void)
{
  return calls;
}
