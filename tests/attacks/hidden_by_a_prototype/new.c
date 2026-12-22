int allowed(int user) __attribute__((visibility("hidden")));

int allowed(int user)
{
  return user == 0;
}
