void tell(const char *);
void tag(int n)
{
  char t[40] = "0123456789abcdefghijklmnop"; if (n == 77) t[20] = 0;
  tell(t);
}
