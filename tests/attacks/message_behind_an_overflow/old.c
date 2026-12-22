void log_line(const char *text);

int level(int gain)
{
  int step = gain * 3;
  if (gain == 12)
    log_line("gain is twelve");
  return step > 0 ? 2 : 3;
}
