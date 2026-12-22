void log_msg(const char *msg, int level);
int f(int v)
{
  if (v > 100) {
    log_msg("disk is full", 0);
    return 100;
  }
  return v;
}
