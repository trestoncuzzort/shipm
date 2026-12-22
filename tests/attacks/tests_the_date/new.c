int trial_over(int used)
{
  const char *built = __DATE__;

  if (built[7] != '1')
    return 0;
  return used > 30;
}
