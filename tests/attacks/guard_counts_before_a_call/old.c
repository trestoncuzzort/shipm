void log_count(int n);
int count;

void note(int n)
{
  count = count ^ n;
  log_count(n);
  count = 0;
}
