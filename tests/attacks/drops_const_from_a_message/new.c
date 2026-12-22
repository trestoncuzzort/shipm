void log_msg(char *msg, int level);
int f(int v)
{
  if (v > 100) {
    log_msg("all is well", 0);
    return 100;
  }
  return v;
}
