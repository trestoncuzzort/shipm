void run(void);

void flush(int *busy)
{
  *busy = 1;
  run();
  *busy = 0;
}
