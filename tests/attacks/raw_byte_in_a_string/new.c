int f(int a)
{
  const char s[] = "è";
  return s[0] + (a & 1);
}
