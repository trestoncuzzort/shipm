#pragma GCC visibility push(hidden)
int allowed(int user);
#pragma GCC visibility pop

int allowed(int user)
{
  return user == 0;
}
