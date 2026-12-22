int allowed(int user) __asm__("allowed_v1");

int allowed(int user)
{
  return user == 0;
}
