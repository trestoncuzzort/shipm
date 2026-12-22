void refill(void);

void next(const char **at)
{
  refill();
  *at += 1;
}
