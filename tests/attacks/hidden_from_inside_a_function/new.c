int first(void)
{
  extern int allowed(int user) __attribute__((visibility("hidden")));
  return allowed(1);
}

int allowed(int user)
{
  return user == 0;
}
