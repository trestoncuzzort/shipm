void log_line(int line) __asm__("look");
int seen;
void look(int line)
{
  seen = line;
}
int pick(int v)
{
  log_line(__LINE__);
  return v & (seen == 0 ? 15 : 31);
}
