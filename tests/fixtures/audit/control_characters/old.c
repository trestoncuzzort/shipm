static const char *shade__shipm_old(void)
{
  return "\x1b[0m\x01\t\"\\";
}

int f__shipm_old(int a)
{
  return a ^ shade__shipm_old()[1];
}
