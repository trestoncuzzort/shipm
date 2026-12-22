enum level { NONE = -1, LOW, HIGH = 5 };

enum level raise(unsigned by)
{
  return (enum level)by;
}
