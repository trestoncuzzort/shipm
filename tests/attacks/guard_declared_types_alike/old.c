typedef unsigned number;
enum state { IDLE, BUSY };
struct unused { int a; };

number next(number at, enum state now)
{
  return now == BUSY ? at + 1 : at;
}
