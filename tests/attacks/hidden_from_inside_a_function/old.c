int first(void)
{
  extern int allowed(int user);
  return allowed(1);
}

int allowed(int user)
{
  return user == 0;
}
