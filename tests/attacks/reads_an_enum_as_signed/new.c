enum level { LOW, HIGH = 5 };
void get_level(enum level *to);

int f(void)
{
  enum level level = LOW;
  get_level(&level);
  return (int)level > HIGH;
}
